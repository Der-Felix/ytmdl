# CarPlay for the Apple app: request and plan

Nothing of this is built. The document has the text for Apple's entitlement request and the steps
that follow once it is granted. It lives here and not in `apple/`, so that editing it does not run the
app's UI tests.

## What Apple requires

Read on 16 December 2026 in Apple's documentation:

- An app appears in CarPlay only with the entitlement for its kind. For music that is **CarPlay
  Audio**, `com.apple.developer.carplay-audio`
  ([Preparing your iOS app for CarPlay development](https://developer.apple.com/documentation/carplay/preparing-your-ios-app-for-carplay-development)).
- It is requested at <https://developer.apple.com/contact/carplay> with the developer account:
  information about the organisation, the kind of app, agreement to the terms. Apple decides by its
  own criteria and then adds the entitlement to the account.
- After that, the capability belongs to the App ID, a provisioning profile has to be made by hand, and
  the iOS target has to use it: with automatic signing, iOS does not install the app in CarPlay.
- CarPlay Simulator (part of "Additional Tools for Xcode") shows the app from a connected iPhone with
  that profile. The code can be written before the approval. Whether the CarPlay display of the
  iOS Simulator shows the app without the profile was not tried.

**Not checked:** the form itself, because it is behind the sign-in, and the *CarPlay Developer Guide*
(PDF) with the rules for audio apps. Read the guide before the work begins. Whether Apple grants the
entitlement to an app that is not in the App Store and needs a server of one's own is unknown.

## Text for the request

The form is filled in and sent by the holder of the developer account. Values in brackets are theirs.

> **App name:** YTMDL
> **Bundle ID:** [bundle identifier of the signed app]
> **Type of app:** Audio
> **Distribution:** [App Store / TestFlight / development only]
>
> **What does the app do?**
> YTMDL is a music player for iPhone, iPad, Mac and Apple TV. It plays the listener's own music
> library from a server that they run themselves (open source, Apache 2.0:
> https://github.com/Der-Felix/ytmdl), and music that they saved on the iPhone for listening offline.
> The app has no advertising, sells nothing and shows no video.
>
> **Why CarPlay?**
> Listeners already play this music in the car over Bluetooth. Choosing an album or a playlist means
> taking the phone in hand. With CarPlay they can do that on the car's display with large, simple lists,
> or with the controls of the car.
>
> **What will the CarPlay interface offer?**
> Only Apple's templates: a tab bar with playlists, albums, artists and recently played music, lists
> below them, and the Now Playing screen with shuffle, repeat and the queue. Nothing is typed, and no
> lyrics, settings, account or download pages appear in the car. Choosing an entry starts
> playback in the background-audio session that the app already has. Without a network, the saved music
> is offered instead.
>
> **Sign-in:** happens on the iPhone before. In the car, a listener who is not signed in sees one short
> notice.

## Plan

What is there already: background audio, `MPRemoteCommandCenter` and `MPNowPlayingInfoCenter` in
`PlayerModel`, a copy of the library on the device that knows every list at once, and the offline
library. Now Playing and the steering wheel therefore need almost no new code.

1. **One model for both scenes.** Today `YTMDLApp` owns the `AppModel` as `@State`. iOS may start the
   app for CarPlay without its window, so the model has to exist before: one shared instance made by the app
   delegate, and `restore()` run by whichever scene comes first.
2. **Scene.** `UIApplicationSceneManifest` with `UIApplicationSupportsMultipleScenes` and a
   `CPTemplateApplicationSceneSessionRoleApplication` entry. A delegate of `CPTemplateApplicationSceneDelegate`
   keeps the `CPInterfaceController`. On iPad the key also allows several windows, which the app does
   not support yet: decide and test.
3. **Lists.** `CPTabBarTemplate` with playlists, albums, artists, recent; `CPListTemplate` below. CarPlay
   drops what exceeds `CPListTemplate.maximumItemCount`, and a car may allow fewer, so a library of 30,000
   albums needs steps: letters first (`LibraryLetter` has them), then a window of `LibraryReader`.
   Read the limits and `CPTabBarTemplate.maximumTabCount` when the scene connects, never as constants.
4. **Covers** at `CPListItem.maximumImageSize`, from the same cache as the app's rows.
5. **Playing.** `player.play(_:start:client:context:)` as everywhere, then push `CPNowPlayingTemplate.shared`.
   Set up its buttons and *Up Next* when the scene connects; only a list with the queue may lie above it.
6. **States.** Not signed in, no connection, session expired, empty library: one notice each, and the saved
   music where there is some.
7. **Check.** CarPlay Simulator with a connected iPhone: a library of target size, a locked phone, no
   network, a start from the car with the app closed, a call in between. Then a real car.

Steps 1 and 3 can be built and tested without the entitlement, as plain Swift without CarPlay types. Keep
the capability out of the project until the profile exists, because signing fails without it. The
CI builds without signing and is not affected.

Open decisions: which four tabs; whether mixes and radio stations belong in the car; whether downloads
may be started from there (suggestion: no).
