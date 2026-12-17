# Sign-in and saves from the desktop and phone apps

Status: the tracker's side is built: for sign-on, `app`, `challenge` and `state` on `/v1/auth/login`, the code at the
callback, and `/v1/auth/app/token`, `/refresh` and `/logout`; for saves, `app: true` on `docs/save`,
`/v1/docs/save/start` and the account check at the callback. The desktop and phone apps sign on and save through it;
the phone builds are checked in CI but have not yet run on a phone. This is the tracker change the Dioxus app ([dioxus-port.md](dioxus-port.md)) needs before its desktop and
phone builds can sign on and save. The web build the
dashboard image serves at `/` needs none of it, because it runs on the dashboard's origin and uses the cookie flows as they are.

Before this, the desktop and phone apps signed in with a pasted person token and kept it in memory, and Save was off
in an app window with the reason on the button. Two things in the tracker stopped more:

- **Sign-on ends in a cookie.** The callback of `/v1/auth/login/{provider}` sets `kbl_refresh` (HttpOnly,
  SameSite=Strict, Path=/v1/auth) and sends the browser to a return path, which `safe_return` keeps to a path on the
  dashboard's origin ([sign-in.md](sign-in.md#flow)). An app's HTTP client is not that browser, so the cookie never
  reaches it.
- **A save is bound to the browser that asked.** `POST .../docs/save` sets a binding cookie on the caller and answers
  GitHub's authorize URL; GitHub's callback must arrive with that cookie
  ([spec-editor.md](spec-editor.md#saving-as-a-pull-request)). An app that asks and then opens the system browser
  sends GitHub's callback from a browser without the cookie, and the tracker refuses it.

## Decisions

- **The system browser, never a webview in the app.** Sign-on and GitHub's authorization open in the browser the
  person already uses, as RFC 8252 (OAuth 2.0 for native apps) asks, because a webview in the app can read what is
  typed into it, and the person's IdP and GitHub sessions are in their own browser.
- **The app gets a one-time code, not tokens, in the redirect.** The tracker answers the app's redirect with a code
  that lives 60 seconds and works once, and the app trades it for tokens over a direct call with a PKCE verifier only
  it holds. A redirect can be seen by other apps on the device (a custom scheme can be claimed twice); a code without
  the verifier is worth nothing.
- **Redirects the tracker allows.** On a desktop, `http://127.0.0.1:<port>/kbl/callback` with any port, where the app
  listens for one request, because RFC 8252 section 7.3 makes loopback the reliable choice and a fixed port could be
  taken. On a phone, `kbl://signed-in`, and later an https link the app claims, which only that app can receive. Any
  other redirect is refused before the IdP is asked.
- **The refresh token goes in the body, and the app keeps it in the system's keychain.** Keychain on macOS and iOS,
  Credential Manager on Windows, Secret Service on Linux, Keystore on Android. The app's access and gateway tokens stay
  in memory, as on the web. Rotation, the 5 second grace for a retry, reuse ending the session, the 12 hour absolute
  life and the caps on sessions are the cookie's rules unchanged ([sign-in.md](sign-in.md#tokens)).
- **The app's routes take no cookie.** They read the token from the body, so a page in a browser cannot make them act
  for anyone, and they need no `x-kbl-auth` header. The cookie routes stay as they are.
- **A save from the app starts in the browser.** The app asks for the save and gets a one-time start link instead of
  GitHub's URL. Opening it in the system browser sets the binding cookie there and goes on to GitHub, so GitHub's
  callback comes back to the browser that holds the cookie, as it does now.
- **The app learns how the save ended from the log.** It already follows `work.events`, and `doc_saved` or
  `doc_save_failed` end the request that `doc_save_requested` opened, so the browser's last page only has to say the
  save is done and the person can go back to KBL. A `kbl://saved` redirect is a convenience on phones, never the
  channel.
- **The session starts at the trade, not at the callback.** The callback keeps the code's hash with the person, their
  email and the challenge, and `POST /v1/auth/app/token` opens the session. A code that is never traded leaves no
  session behind, and the trade checks the token file again, so a person removed in the minute between is refused.
- **A wrong verifier spends the code.** The code is taken out before anything is checked, so it cannot be tried with
  a second verifier.
- **Failures go back to the app.** Once the login cookie names an app's redirect, a refused or cancelled sign-in
  ends at `<redirect>?error=<code>&state=<s>` with the same fixed codes the dashboard gets, so the app can say what
  went wrong. A `/login` call whose `app`, `challenge` or `state` is not of its form gets a 400 and goes nowhere,
  because its redirect is not trusted.
- **The app's state is 16 to 128 base64url characters.** It goes back in the redirect's query without escaping, and
  16 is enough for the app to draw it at random.
- **`kbl://signed-in` to start with on phones.** A claimed https link needs a domain that serves
  `apple-app-site-association` and `assetlinks.json`; until a deployment has one, the custom scheme is safe enough
  because the code is useless without the verifier.
- **The app finds its save by the text's digest.** The request number is drawn only when the callback writes
  `doc_save_requested`, after the person is back from GitHub, so `docs/save` answers the start link and the digest of
  the text, and the app follows the person's `doc_save_requested` for that doc and digest, then `doc_saved` or
  `doc_save_failed` for its request.
- **A refused account fails on the log.** The account check runs after `doc_save_requested` is written and before
  anything goes to GitHub, so the app sees `doc_save_failed` `no_access`. What fails before that (GitHub refuses the
  code, the person cancels at GitHub, the role is gone) is said only on the browser's page, as for the dashboard,
  and the app stops waiting when the ten minutes a save may wait are over.
- **No email permission, no save from an app.** If GitHub does not show the account's primary verified email (the App
  lacks the Email addresses permission, say), the save fails as `no_access` with that reason. Saves from the
  dashboard do not need it.
- **The GitHub account must be the person's.** With a start link, the cookie no longer proves that the browser at
  GitHub is the person's own. For a save started from the app, the callback reads the GitHub user and refuses the save
  (`doc_save_failed`, `no_access`) unless its primary verified email maps to the person who asked, by the same rule
  the GitHub sign-in provider uses. A leaked start link then cannot get someone else's GitHub account to commit the
  person's text.

## Sign-on

```mermaid
sequenceDiagram
  autonumber
  participant A as App (desktop or phone)
  participant B as System browser
  participant T as Tracker /v1/auth
  participant I as IdP
  A->>A: draw verifier V, challenge S256(V), app state s
  A->>B: open /v1/auth/login/{provider}?app=<redirect>&challenge=<c>&state=<s>
  B->>T: GET /v1/auth/login/{provider}?app=...
  Note over T: redirect allowed? seal redirect, challenge and s into kbl_login with the usual state, nonce, PKCE
  T-->>B: 302 to the IdP, Set-Cookie kbl_login
  B->>I: sign in
  I-->>B: 302 /v1/auth/callback/{provider}
  B->>T: callback (kbl_login)
  Note over T: the usual checks; the session is created with no refresh cookie
  T-->>B: 302 <redirect>?code=<one-time>&state=<s>
  B->>A: the redirect reaches the app (loopback listener or kbl://)
  A->>T: POST /v1/auth/app/token {code, verifier}
  Note over T: code unused, under 60 s, and S256(verifier) is the sealed challenge
  T-->>A: access_token, id_token, expires_in, person, gateway, refresh_token
  A->>T: POST /v1/auth/app/refresh {refresh_token} before expiry
  A->>T: POST /v1/auth/app/logout {refresh_token}
```

The app checks that `state` is the one it drew before it trades the code. The loopback listener answers one request
on `127.0.0.1` only, shows a page that says the person can close the tab, and stops.

## Saving

```mermaid
sequenceDiagram
  participant A as App
  participant B as System browser
  participant T as Tracker
  participant G as GitHub
  participant L as work.events
  A->>T: POST .../docs/save {doc, base, text, mode, app: true}
  Note over T: the usual checks and limits; text kept in memory (10 min); no binding cookie yet
  T-->>A: start link /v1/docs/save/start?ticket=<one-time> and the text's digest
  A->>B: open the start link
  B->>T: GET /v1/docs/save/start?ticket
  Note over T: ticket unused and under 2 min: set the binding cookie, mark the save as from the app
  T-->>B: 302 to GitHub's authorize URL
  B->>G: authorize
  G-->>B: 302 /v1/docs/save/callback
  B->>T: callback (binding cookie)
  T->>G: trade the code; GET /user and its emails
  Note over T: the GitHub user's verified email must map to the person who asked
  T->>L: doc_save_requested, then doc_saved or doc_save_failed
  T-->>B: a page that says the save is done (or kbl://saved on a phone)
  L-->>A: the app sees doc_save_requested with its digest, then doc_saved or doc_save_failed
```

## What changes in the tracker

| Route | Change |
|---|---|
| `GET /v1/auth/login/{provider}` | Takes `app`, `challenge` and `state` together or not at all. `app` must be an allowed redirect and `challenge` 43 base64url characters; they are sealed into `kbl_login` like the return path, so starting a login still keeps no state |
| `GET /v1/auth/callback/{provider}` | For an app login, sets no cookie and redirects to the sealed redirect with a one-time code, kept as its hash for 60 seconds with the person, their email and the challenge; or with `error` and `state` when the sign-in failed |
| `POST /v1/auth/app/token` | New. `{code, verifier}`. Refused unless the code is unused, unexpired, its challenge matches and the token file still has the person. Opens the session and answers the refresh answer's fields plus `refresh_token` |
| `POST /v1/auth/app/refresh`, `POST /v1/auth/app/logout` | New. The cookie routes' behaviour with the token in the body |
| `POST /v1/work/features/docs/save` | Takes `app: true`, answers a start link and the text's `digest` instead of GitHub's URL, and sets no cookie |
| `GET /v1/docs/save/start` | New. Takes a ticket once within 2 minutes, sets the binding cookie and redirects to GitHub |
| `GET /v1/docs/save/callback` | For a save from the app, checks the GitHub user's verified email against the person, and ends on a page rather than a dashboard path |

The sign-in file gains no setting: the allowed redirects are fixed by the tracker, not configured, so a deployment
cannot widen them by mistake.

## Threats

| Threat | What stops it |
|---|---|
| Another app on the device receives the redirect | The code needs the verifier, which never leaves the app; the code works once, for 60 seconds |
| A page makes a browser start an app login aimed at an attacker's listener | The redirect must be `127.0.0.1` on the same device or `kbl://`; nothing goes to another host |
| A page signs the person's app in as the attacker (login fixation) | The app refuses a redirect whose `state` it did not draw; the login cookie is still bound to the browser that started |
| A stolen refresh token | The keychain holds it, out of other apps' reach; rotation ends the session on reuse; logout and removal from the token file end it as on the web |
| A leaked save start link | It works once, for 2 minutes, and the save is refused unless the GitHub account that authorizes belongs to the person who asked |
| A tracker restart mid-flow | As today: sessions and saves in memory are lost, the code or ticket stops working and the person starts again |

## In the app

- On desktop, the providers' buttons open the system browser with the flow above, and the sign-in shows that it
  waits for the browser, with Stop waiting. The refresh token goes to the keychain, so a restart signs back in
  without asking. Sign out calls the logout route, deletes the token and goes back to the sign-in screen.
- Save in an app window opens the start link and shows the request as waiting until the log answers.
- On a phone, the same buttons open the system browser with `kbl://signed-in` as the redirect, and the app takes the
  link when the browser hands it back. The phone has no `KBL_LINK`, so a `kbl://open?…` link, with the view link's
  query, names its board; the app asks before it opens one and keeps it for the next start.

### Decisions in the desktop app

- Decision: `keyring` 4 with its default (`v1`) stores, because they are the platform's own (Keychain Services,
  Credential Manager, Secret Service) and the Linux one speaks D-Bus in Rust, so the build needs no system library
  and CI installs nothing new. It does not cover iOS or Android; phones use the stores below.
- Decision: `opener`'s `open_browser`, because it honours `$BROWSER` and opens the default browser on each desktop
  without a webview.
- Decision: one keychain entry per tracker address (service `KBL sign-in`), so two trackers keep two sessions and
  the link's `tracker=` picks the one in use.
- Decision: a keychain the app cannot reach (a Linux desktop with no Secret Service running) is not an error. The
  session then lives in memory only and the next start asks again; the reason goes to the log.
- Decision: the token the tracker answers is kept before anything else uses the new session, so a refresh token is
  never lost to a crash after the tracker rotated it. If the app stops between the tracker's answer and the
  keychain's write, the kept token is the old one, which the tracker refuses after the 5 second grace, and the
  person signs in again.
- Decision: the listener lives for one sign-on and at most ten minutes, the life of the tracker's login cookie. It
  answers a request that is not its own callback (another path, another state, a favicon) with a 404 and waits on,
  so a browser's extra request or a page probing ports cannot end the sign-on or sign the app in as someone else.
- Decision: the browser's last page is the listener's own, with `default-src 'none'`, and never shows the code.
- Decision: a sign-in's failure (the IdP refused, the email is not on the team list) comes back to the app as the
  tracker's error code and is shown with the same sentence the dashboard uses.
- Decision: Save in the desktop app sends `app: true` and no `return`, opens the start link in the system browser and
  says to approve the save there. It opens a link only when it is http or https, names `/v1/docs/save/start` with a
  plain ticket and no user name, and comes with a digest of the artifact-id form; anything else is said as a failed
  save and nothing opens.
- Decision: the app follows the save by reading the Artifacts page again whenever the followed log moves, and every
  15 seconds besides, rather than folding the save records itself. The page already carries the doc's last save with
  its digest, so the editor matches it by digest and by a request number newer than the one the doc had when Save
  was pressed, which keeps an older save of the same text from being taken for this one.
- Decision: the app stops waiting after ten minutes with nothing in the log, the time the tracker keeps the text,
  and says nothing was saved. Once GitHub let the save through it waits up to ten more for the tracker to end it,
  and then points at the artifact's row. Pressing Save again starts a new save and follows that one instead.
- Decision: the result is said in the editor with the dashboard's sentences: the saved line, or the failure's code
  in words. The draft stays on the device either way, as on the web.

### Decisions in the phone app

- Decision: `keyring-core` with `android-native-keyring-store` on Android and `apple-native-keyring-store`'s
  `protected` store on iOS, because `keyring` 4's default stores stop at the desktop and these are the same API the
  desktop code already uses. On Android each secret is sealed with a key the Android Keystore holds and kept in the
  app's own shared preferences; on iOS it is in the data-protection keychain, in the app's access group and not
  synced to iCloud. The same `KBL sign-in` entry per tracker as on desktop.
- Decision: `webbrowser` to open the system browser, because Dioxus already opens links with it on both phones and
  `opener` covers only desktops. On iOS it has to run on the main thread, where the app's tasks run.
- Decision: iOS hands a `kbl://` link to the app's delegate, which tao passes on as an `Opened` event; the app takes
  it through Dioxus's custom event handler. Android puts the link in the activity's intent. The app's own manifest
  (`app/android/AndroidManifest.xml`, dx's with two changes) makes the activity a single task, so the link comes back
  to the running app instead of starting a second activity that the webview cannot share, and its activity
  (`app/android/MainActivity.kt`) makes a new link the activity's intent. The app reads `getIntent().getDataString()`
  through JNI every 300 ms while a sign-in waits and every half second besides, and takes a link only when it
  changes.
- Decision: the app takes only `kbl://signed-in` and `kbl://open` links, keeps at most eight that wait to be read and
  drops the rest. A `kbl://signed-in` link counts only while a sign-in waits and only with the state that sign-in drew,
  as the desktop listener does; links left from an earlier sign-in are dropped when a new one starts. If the system
  ends the app while the person is in the browser, the verifier is gone with it, and the link that comes back is
  ignored: the person presses the provider's button again.
- Decision: a phone has no `KBL_LINK`, so the board comes from a `kbl://open?gateway=…&room=…&token=…&tracker=…`
  link: the same query as a desktop view link. A link that names neither a tracker nor a room, or is longer than
  4,096 characters, opens nothing.
- Decision: the app asks before it opens a board, naming the tracker's host, the gateway's host and the room, with
  Open board and Not now. Any page can send a `kbl://open` link, and a board's tracker is where the person signs in,
  so a link must not change it unseen. The board already open needs no question.
- Decision: the board's link is kept in the keychain (service `KBL link`) for the next start, because it may carry the
  view token. Opening another board ends this run's session in memory and starts the page again; each tracker's
  refresh token stays in its own entry, so going back to a board signs back in without asking.
- Decision: saves on a phone are the desktop's: the start link opens in the system browser and the editor follows
  the save in the log. The tracker's last page says the save is done; nothing comes back to the app by link.
- Decision: CI checks both phones with clippy on their own targets (`aarch64-linux-android` with the runner's NDK,
  `aarch64-apple-ios` on macOS), and builds the Android package with dx so the manifest and activity are checked too.
  Nothing has run on a phone yet.
