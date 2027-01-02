---
layout: home

hero:
  name: "YTMDL"
  text: "Your self-hosted music library"
  tagline: "Follow artists, discover daily mixes and listen with synced lyrics. YTMDL 2 runs on Rust and WebAssembly."
  image:
    src: /logo-mark.png
    alt: YTMDL Brand Logo
  actions:
    - theme: brand
      text: Get Started →
      link: /getting-started
    - theme: alt
      text: Watch the demos
      link: "#see-it-in-action"
    - theme: alt
      text: GitHub
      link: https://github.com/Der-Felix/ytmdl

features:
  - icon: 🎧
    title: Native Opus Audio
    details: Prefers native Opus streams when available, avoiding unnecessary re-encoding. Verifies stream properties with ffprobe and preserves standard metadata.
  - icon: 🎛️
    title: Integrated Web Player
    details: Persistent in-browser audio engine with gapless playback, 10-band graphic EQ, parametric filters, crossfade, and synchronized lyrics display.
  - icon: 📜
    title: Multi-Tier Lyrics Resolution
    details: Resolves synchronized .lrc and plain .txt lyrics seamlessly via LRCLIB, YouTube Music, and an optional Genius fallback chain.
  - icon: 🔄
    title: Automated Artist Subscriptions
    details: Track artist discographies, automatically queue new releases, and sync catalogs with starvation-protected fair scheduling.
  - icon: 🗄️
    title: Media Server Standardized
    details: Strict directory structure (Artist/YYYY - Album/NN - Title.opus) optimized for Jellyfin, Navidrome, Plex, and Emby with cover art sidecars.
  - icon: 🛡️
    title: Reliable Storage & Audits
    details: Two-phase atomic staging to local disks or host-mounted SMB/CIFS shares, protected by a Storage Identity Guard and non-destructive repair previews.
---

<div class="hero-showcase">
  <div class="hero-showcase-window">
    <img src="/screenshots/listen.png" alt="YTMDL listening page with personal mixes and the mini player" />
  </div>
</div>

<div class="tour">

## See it in action

<div class="tour-grid">
  <figure>
    <video controls muted playsinline preload="none" width="1600" height="1000" poster="/screenshots/player.webp" src="/videos/demo-listen.mp4" aria-label="Listening demo video without sound"></video>
    <figcaption><strong>Listen.</strong> Home, library, synced lyrics, equalizer and queue. 28 seconds, silent.</figcaption>
  </figure>
  <figure>
    <video controls muted playsinline preload="none" width="1600" height="1000" poster="/screenshots/downloads.webp" src="/videos/demo-collect.mp4" aria-label="Collecting demo video without sound"></video>
    <figcaption><strong>Collect.</strong> Download queue, subscriptions and playlists. 27 seconds, silent.</figcaption>
  </figure>
</div>

## A closer look

<div class="tour-grid">
  <figure>
    <a href="/features/listening"><img src="/screenshots/mixes.webp" width="2160" height="1350" loading="lazy" alt="Page with genre, time of day and artist mixes" /></a>
    <figcaption><strong>Daily mixes.</strong> Built from your own library and history, on your server.</figcaption>
  </figure>
  <figure>
    <a href="/features/player"><img src="/screenshots/equalizer.webp" width="2160" height="1350" loading="lazy" alt="Ten-band equalizer with the Bass Boost preset" /></a>
    <figcaption><strong>Equalizer.</strong> Ten bands with presets, or parametric filters.</figcaption>
  </figure>
  <figure>
    <a href="/features/library"><img src="/screenshots/library.webp" width="2160" height="1350" loading="lazy" alt="Album grid with genre and release type filters" /></a>
    <figcaption><strong>Library.</strong> Albums, tracks and artists with search and filters.</figcaption>
  </figure>
  <figure>
    <a href="/features/library"><img src="/screenshots/album.webp" width="2160" height="1350" loading="lazy" alt="Album page with track list, format and lyrics state" /></a>
    <figcaption><strong>Albums.</strong> Format, lyrics state and favorites for every track.</figcaption>
  </figure>
  <figure>
    <a href="/features/playlists_favorites"><img src="/screenshots/playlist.webp" width="2160" height="1350" loading="lazy" alt="Playlist with cover collage and tracks" /></a>
    <figcaption><strong>Playlists.</strong> Your own order, with a cover made from the music in it.</figcaption>
  </figure>
  <figure>
    <a href="/features/subscriptions"><img src="/screenshots/subscriptions.webp" width="2160" height="1350" loading="lazy" alt="Subscribed artists with check times and download settings" /></a>
    <figcaption><strong>Subscriptions.</strong> New releases of the artists you follow.</figcaption>
  </figure>
</div>

<figure>
  <img src="/screenshots/mobile.webp" width="2160" height="1350" loading="lazy" alt="Home, library and player on a phone" />
  <figcaption><strong>On your phone.</strong> The same interface, fitted to a small screen.</figcaption>
</figure>

<p class="tour-note">The interface is in German. Every artist, album, cover and lyric shown is invented, and the download queue is simulated.</p>

</div>

<div class="home-quickstart">
  <div class="home-quickstart-title">⚡ Install YTMDL 2.0.0</div>
  <div class="home-quickstart-desc">Download <code>SHA256SUMS</code>, <code>local-compose.tar.gz</code> and the image for your architecture from the <a href="https://github.com/Der-Felix/ytmdl/releases/tag/v2.0.0">official release</a> into an empty directory, then run:</div>

```sh
set -e
arch=arm64 # use amd64 on x86-64
image="ytmdl-rust-2.0.0-linux-$arch.tar.gz"
for file in local-compose.tar.gz "$image"; do
  awk -v file="$file" '$2 == file { print }' SHA256SUMS | shasum -a 256 -c -
done
docker load --input "$image"
tar -xzf local-compose.tar.gz
umask 077
config=$(mktemp "$HOME/.ytmdl-v2.XXXXXXXX")
printf 'YTMDL_V2_DB_PASSWORD=%s\nYTMDL_V2_IMAGE=ytmdl-rust:2.0.0-%s\n' "$(openssl rand -hex 32)" "$arch" > "$config"
printf 'Save this configuration path for restarts: %s\n' "$config"
docker compose --env-file "$config" -f compose.rust.yaml up --no-build -d
```

  <div style="margin-top: 14px; font-size: 0.9rem; color: var(--vp-c-text-2);">
    Then open <code>http://127.0.0.1:18080</code> to complete first-run setup. Read the full <a href="/getting-started">Getting Started Guide →</a>
  </div>
  <div style="margin-top: 8px; font-size: 0.9rem; color: var(--vp-c-text-2);">
    New here? See the <a href="/faq">FAQ</a>, <a href="/troubleshooting">Troubleshooting</a>, and <a href="/tips">Tips &amp; Best Practices</a>.
  </div>
</div>
