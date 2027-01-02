//! Copy a quiescent, trusted local library to a new directory. No deletions.
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection, postgres::PgConnectOptions};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

fn create_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}
fn copy_file(src: &Path, dst: &Path, buf: &mut [u8]) -> io::Result<()> {
    let mut input = File::open(src)?;
    let mut output = File::create_new(dst)?;
    let mut hash = Sha256::new();
    loop {
        let n = input.read(buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    output.sync_all()?;
    drop(output);
    let mut verify = File::open(dst)?;
    let mut actual = Sha256::new();
    loop {
        let n = verify.read(buf)?;
        if n == 0 {
            break;
        }
        actual.update(&buf[..n]);
    }
    if hash.finalize() != actual.finalize() {
        return Err(io::Error::other("copy mismatch"));
    }
    Ok(())
}
fn copy_tree(source: &Path, target: &Path) -> io::Result<usize> {
    let source = source.canonicalize()?;
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("no parent"))?
        .canonicalize()?;
    if parent.starts_with(&source) || !source.is_dir() {
        return Err(io::Error::other("invalid library roots"));
    }
    create_dir(target)?;
    let mut stack = vec![(source, target.to_path_buf())];
    let mut buf = vec![0; 256 * 1024];
    let mut count = 0;
    while let Some((src, dst)) = stack.pop() {
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = dst.join(entry.file_name());
            if kind.is_dir() {
                create_dir(&path)?;
                stack.push((entry.path(), path));
            } else if kind.is_file() {
                copy_file(&entry.path(), &path, &mut buf)?;
                count += 1;
            } else {
                return Err(io::Error::other("unsupported library entry"));
            }
        }
    }
    Ok(count)
}

pub async fn run(options: PgConnectOptions) -> Result<(), &'static str> {
    let root = |key| {
        env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or("absolute library paths required")
    };
    let source = root("YTMDL_LIBRARY_SOURCE")?;
    let target = root("YTMDL_LIBRARY_TARGET")?;
    let mut conn = PgConnection::connect_with(&options)
        .await
        .map_err(|_| "database unavailable")?;
    let mut tx = conn
        .begin()
        .await
        .map_err(|_| "cannot begin library check")?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(|_| "cannot set read-only mode")?;
    let mut after = String::new();
    let mut checked = 0;
    loop {
        let rows = sqlx::query_as::<_, (String, String, i64)>(
            "SELECT id,path,size_bytes FROM files WHERE ($1='' OR id>$1) ORDER BY id LIMIT 512",
        )
        .bind(&after)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| "cannot read library inventory")?;
        if rows.is_empty() {
            break;
        }
        for (id, path, size) in rows {
            if id.is_empty()
                || path.is_empty()
                || !Path::new(&path)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err("invalid inventory entry");
            }
            let mut file = source.clone();
            for component in Path::new(&path).components() {
                file.push(component);
                if file
                    .symlink_metadata()
                    .map_err(|_| "missing library entry")?
                    .is_symlink()
                {
                    return Err("library symlink refused");
                }
            }
            let meta = file.metadata().map_err(|_| "missing library file")?;
            if !meta.is_file() || size < 0 || (size != 0 && meta.len() != size as u64) {
                return Err("library file metadata mismatch");
            }
            after = id;
            checked += 1;
        }
    }
    tx.commit()
        .await
        .map_err(|_| "cannot finish inventory check")?;
    let count = copy_tree(&source, &target)
        .map_err(|_| "library copy failed, do not use partial target")?;
    println!("checked {checked} inventory rows, copied and verified {count} files");
    Ok(())
}
