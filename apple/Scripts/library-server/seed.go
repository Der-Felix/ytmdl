// Command apple-library-seed fills the database of library-server.py with the
// synthetic library of the backend's tests and gives every release with tracks a cover.
//
// It needs the internal packages of the backend without being part of it:
// library-server.py compiles it with `go build -overlay` as if it were
// backend/cmd/apple-library-seed.
package main

import (
	"bytes"
	"context"
	"database/sql"
	"flag"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"log"
	"os"
	"path/filepath"
	"testing"
	"time"

	"golang.org/x/sys/unix"

	"ytdm/backend/internal/database"
	"ytdm/backend/internal/database/dbtest"
)

// seeder is the part of testing.TB that SeedLibrary uses.
type seeder struct{ testing.TB }

func (seeder) Helper()                         {}
func (seeder) Fatal(args ...any)               { log.Fatal(args...) }
func (seeder) Fatalf(format string, a ...any)  { log.Fatalf(format, a...) }
func (seeder) Logf(format string, args ...any) { log.Printf(format, args...) }

func main() {
	library := flag.String("library", "", "directory of the music library")
	flag.Parse()
	if *library == "" {
		log.Fatal("-library is missing")
	}
	db, err := database.Open(context.Background(), database.Options{
		URL: os.Getenv("MUSICDL_DATABASE_URL"), MaxConns: 8, StartupTimeout: time.Minute, StartupBackoff: time.Second,
	})
	if err != nil {
		log.Fatal(err)
	}
	defer db.Close()

	t := seeder{}
	size := dbtest.LibraryScale(t)
	var tracks int
	if err := db.DB.QueryRow(`SELECT count(*) FROM tracks`).Scan(&tracks); err != nil {
		log.Fatal(err)
	}
	if tracks != 0 {
		log.Fatalf("the database already has %d tracks", tracks)
	}
	start := time.Now()
	dbtest.SeedLibrary(t, db.DB, size)
	log.Printf("seeded %d artists, %d releases, %d tracks in %s", size.Artists, size.Releases, size.Tracks, time.Since(start).Round(time.Second))
	start = time.Now()
	covers, err := writeCovers(db.DB, *library)
	if err != nil {
		log.Fatal(err)
	}
	log.Printf("wrote %d covers in %s", covers, time.Since(start).Round(time.Second))
}

// writeCovers puts a cover of 1200 by 1200 pixels into the folder of every
// release. The files share their blocks (APFS clones) and differ in a few bytes
// behind the image, so each has its own hash without taking the space.
func writeCovers(db *sql.DB, root string) (int, error) {
	base := filepath.Join(root, ".covers")
	if err := os.MkdirAll(base, 0o755); err != nil {
		return 0, err
	}
	const designs = 24
	for i := range designs {
		if err := os.WriteFile(filepath.Join(base, fmt.Sprint(i)), design(i), 0o644); err != nil {
			return 0, err
		}
	}
	rows, err := db.Query(`SELECT DISTINCT regexp_replace(path, '/[^/]+$', '') FROM files ORDER BY 1`)
	if err != nil {
		return 0, err
	}
	defer rows.Close()
	n := 0
	for rows.Next() {
		var dir string
		if err := rows.Scan(&dir); err != nil {
			return n, err
		}
		target := filepath.Join(root, filepath.FromSlash(dir))
		if err := os.MkdirAll(target, 0o755); err != nil {
			return n, err
		}
		cover := filepath.Join(target, "cover.jpg")
		if err := unix.Clonefile(filepath.Join(base, fmt.Sprint(n%designs)), cover, 0); err != nil {
			return n, fmt.Errorf("clone a cover: %w", err)
		}
		file, err := os.OpenFile(cover, os.O_APPEND|os.O_WRONLY, 0)
		if err != nil {
			return n, err
		}
		_, err = fmt.Fprintf(file, "release %d", n)
		if err = cmpErr(err, file.Close()); err != nil {
			return n, err
		}
		n++
	}
	return n, rows.Err()
}

func cmpErr(first, second error) error {
	if first != nil {
		return first
	}
	return second
}

// design draws a gradient with grain, about as large as the covers of providers.
func design(n int) []byte {
	img := image.NewRGBA(image.Rect(0, 0, 1200, 1200))
	for y := range 1200 {
		for x := range 1200 {
			grain := uint8((x*7919 ^ y*104729) % 23)
			img.Set(x, y, color.RGBA{uint8(x/6+n*11) + grain, uint8(y/6+n*37) + grain, uint8((x+y)/12+n*71) + grain, 255})
		}
	}
	var out bytes.Buffer
	if err := jpeg.Encode(&out, img, &jpeg.Options{Quality: 90}); err != nil {
		log.Fatal(err)
	}
	return out.Bytes()
}
