# Roadmap

What is planned for YTMDL, in the order it is meant to happen. This is a statement
of intent, not a promise: items move when something more urgent turns up, and
nothing here has a date. Shipped work is in the [changelog](CHANGELOG.md).

Last updated: 2026-12-04 (v1.12.1).

## Now

Work that is in progress or blocks a release.

- **What the User role may do with the download queue.** A security review in
  December 2026 found that plain users can change the shared download queue
  (priority, pause, resume, retry, cancel of any job) and that nothing limits
  how much one user enqueues. To decide which of these need the Administrator
  role and whether enqueueing gets a per-user limit. Subscriptions can only be
  changed by administrators since the next release; the other findings of that
  review with a high priority shipped in 1.12.1.

- **Check the new theme with real content.** The dashboard, the library, the
  release view and the player page were checked with a filled library at desktop
  width and at 375 px. Downloads, subscriptions, settings and playlists were
  brought to the same standard in 1.6.0 but have only been tested, not looked at
  with a filled library. What remains is that look, from 360 to 1920 px and in
  both themes, and new documentation screenshots, which still show the old look.

## Next

Agreed work that starts when the items above are done.

- **Live recordings the provider does not label.** A live album is recognised by
  its title or, since 1.4.1, by the live markers in its track titles (at least
  three tracks and three quarters of the list). One that has fewer marked tracks
  still shares its tracks' identity with the studio recordings, and its plainly
  titled tracks can still be matched to a studio recording.
- **Show Live and Remix in the library's release-type filter?** The fixed chip
  list offers Album, EP, Single and Compilation only. To decide whether the
  other release types belong there.
- **Apple app.**
  - Move the macOS session items to the data protection keychain. This depends
    on how the app is signed; the DMG is ad-hoc signed today.
  - Decide whether opening a playlist should reload every playlist preview.
- **Smaller findings from the code review that need a decision.**
  - Restarts use up retry attempts of a download.
  - The health endpoint shows the server version without sign-in; `ytmdlctl` and
    the Apple app read it.
  - The pool of pending device sign-ins can be filled from outside.
  - `ytmdlctl recover restore` cannot be reached after a successful update.
  - Database errors are not mapped to specific API errors everywhere.
- **Security hardening from the December 2026 review.**
  - Until the first administrator exists, whoever reaches the instance first
    can create that account. A setup token printed to the server log would
    close the window.
  - The pool of pending device sign-ins can be filled from outside (see
    above), and a link can open the device confirmation with a code already
    filled in, which helps a phishing attempt.
  - `main` and the release tags have no protection, releases are not signed,
    and installations that follow `latest` take whatever is published.
  - Smaller items: the permissions of the CI token, Dependabot and
    `govulncheck`, container hardening (read-only root file system, dropped
    capabilities), allow-lists for ffmpeg protocols, symlinks in the library,
    limits on Genius lyrics requests, a Content Security Policy and HSTS, and
    the web app's offline page.

## Later

Directions that are wanted but not yet planned in detail.

- **Remove the older identity key forms.** Since 1.6.0 stored keys are carried
  over to the current scheme in the background. The code that still reads the
  older remix-title form can go once a release requires a finished migration,
  which is possible since 1.7.0. Tracks held back because their stored
  key no longer follows from their title have no way to be accepted yet.
- **Branch model.** Changes have gone to `main` directly, with `dev` moved up
  afterwards, although the contribution guide names `dev` as the target. Either
  the guide or the practice should change, and `main` should get required checks
  (this also lets GitHub merge a pull request once its checks pass).

## How this list is maintained

Each release moves what it shipped out of this file and into the changelog. An
item is added here when it is agreed, not when it is first mentioned. Bugs go to
the issue tracker; this file is for work that changes what YTMDL does or how it
is built.
