//! Structure checks for uploaded cookie files. Messages name lines, never values.
use crate::auth::Result;
use ytmdl_server::apperr::{AppError, Code};

pub(super) const MAX_FILE: usize = 25 << 20;
const MAX_LINE: usize = 4096;
const MAX_ACCOUNT: usize = 254;

pub(super) fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(Code::InvalidRequest, message)
}

pub(super) fn account(raw: &str) -> Result<String> {
    let label = raw.trim();
    if label.chars().count() > MAX_ACCOUNT {
        return Err(invalid(format!(
            "Session account must not be longer than {MAX_ACCOUNT} characters."
        )));
    }
    if label.chars().any(char::is_control) {
        return Err(invalid(
            "Session account must not contain control characters.",
        ));
    }
    Ok(label.to_owned())
}

/// The label of a "# YTMDL-Account: ..." line in the leading comment block.
pub(super) fn embedded_account(data: &[u8]) -> Option<String> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    for line in data.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(b"#") || line.starts_with(b"#HttpOnly_") || line.len() > MAX_LINE {
            return None;
        }
        let Some((key, value)) = std::str::from_utf8(&line[1..])
            .ok()
            .and_then(|s| s.split_once(':'))
        else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("ytmdl-account") {
            return account(value).ok().filter(|label| !label.is_empty());
        }
    }
    None
}

pub(super) fn validate(data: &[u8]) -> Result<()> {
    if data.is_empty() {
        return Err(invalid("uploaded cookie file is empty"));
    }
    if data.len() > MAX_FILE {
        return Err(invalid(format!(
            "cookie file exceeds maximum allowed size of {MAX_FILE} bytes"
        )));
    }
    if data.contains(&0) {
        return Err(invalid("binary data detected in cookie file"));
    }
    let mut records = 0;
    for (number, line) in (1..).zip(data.split(|b| *b == b'\n')) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let text = line.trim_ascii();
        if text.is_empty() {
            continue;
        }
        if line.len() > MAX_LINE {
            return Err(invalid(format!(
                "line {number} exceeds maximum line length of {MAX_LINE} bytes"
            )));
        }
        let record = match line.trim_ascii_start().strip_prefix(b"#HttpOnly_") {
            Some(record) => record,
            None if text.starts_with(b"#") => continue,
            None => line,
        };
        let malformed =
            |what: &str| invalid(format!("malformed cookie record at line {number}: {what}"));
        let fields: Vec<_> = record
            .split(|b| *b == b'\t')
            .map(<[u8]>::trim_ascii)
            .collect();
        let [domain, subdomains, path, secure, expiry, name, _] = fields.as_slice() else {
            return Err(malformed(&format!(
                "expected 7 tab-separated fields, found {}",
                fields.len()
            )));
        };
        let flag = |v: &[u8]| v.eq_ignore_ascii_case(b"true") || v.eq_ignore_ascii_case(b"false");
        let number = std::str::from_utf8(expiry).is_ok_and(|v| v.parse::<i64>().is_ok());
        for (ok, what) in [
            (!domain.is_empty(), "empty domain"),
            (flag(subdomains), "invalid include-subdomains flag"),
            (!path.is_empty(), "empty path"),
            (flag(secure), "invalid secure flag"),
            (number, "invalid expiry timestamp"),
            (!name.is_empty(), "empty cookie name"),
        ] {
            if !ok {
                return Err(malformed(what));
            }
        }
        records += 1;
    }
    if records == 0 {
        return Err(invalid("no valid cookie records found in file"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROW: &str = ".example.test\tTRUE\t/\tTRUE\t1750000000\tSID\tfixture-secret";
    #[test]
    fn records_and_limits() {
        for text in [
            format!("# Netscape HTTP Cookie File\r\n{ROW}\r\n"),
            format!("#HttpOnly_{ROW}\n"),
            ".example.test\tfalse\t/\tFALSE\t0\tPREF\t".into(),
            format!("# YTMDL-Account: a@example.test\n{ROW}"),
        ] {
            validate(text.as_bytes()).unwrap();
        }
        let long = format!("{ROW}{}", "x".repeat(MAX_LINE));
        for text in [
            "",
            "# only comments\n\n",
            ".example.test\tTRUE\t/\tTRUE\tfixture-secret",
            ".example.test\tYES\t/\tTRUE\t1\tSID\tfixture-secret",
            ".example.test\tTRUE\t/\tTRUE\tfixture-secret\tSID\tx",
            "\tTRUE\t/\tTRUE\t1\tSID\tfixture-secret",
            &format!("{ROW}\0"),
            &long,
        ] {
            let err = validate(text.as_bytes()).unwrap_err();
            assert_eq!(err.code, Code::InvalidRequest);
            assert!(!err.to_string().contains("fixture-secret"));
        }
        let mut full = format!("{ROW}\n").into_bytes();
        while full.len() < MAX_FILE {
            let n = (MAX_FILE - full.len()).min(4096);
            full.extend(std::iter::repeat_n(b'#', n - 1));
            full.push(b'\n');
        }
        validate(&full).unwrap();
        full.push(b'\n');
        assert!(validate(&full).is_err());
    }
    #[test]
    fn account_labels() {
        let find = |text: &str| embedded_account(text.as_bytes());
        let label = Some("a@example.test".to_owned());
        assert_eq!(find("\u{feff}# ytmdl-ACCOUNT:  a@example.test \r\n"), label);
        assert_eq!(find("# Netscape\n\n#YTMDL-Account:a@example.test"), label);
        assert_eq!(find(&format!("{ROW}\n# YTMDL-Account: late")), None);
        assert_eq!(find("#HttpOnly_x\n# YTMDL-Account: late"), None);
        assert_eq!(find("# YTMDL-Account: a\u{7}b"), None);
        assert_eq!(account(&"ü".repeat(254)).unwrap().chars().count(), 254);
        assert!(account(&"ü".repeat(255)).is_err() && account("a\nb").is_err());
        assert_eq!(account("  ").unwrap(), "");
    }
}
