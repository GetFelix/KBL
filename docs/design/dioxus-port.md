# The Dioxus port

The dashboard in `dashboard/` is TypeScript drawn by hand over the fold in `wasm/`. `app/` is the same page in
Rust with [Dioxus 0.7](https://dioxuslabs.com/learn/0.7/), so one codebase draws it on the web, as a desktop app
and on phones, in the GetFelix design language (the specimen-dark look). It reads the same log through the same
fold (`kbl-wasm`'s `Folder`, used as a Rust library), so every count and age matches the TypeScript page.

The port lands in parts. The TypeScript page stays the shipped dashboard until the last part replaces it; until
then a view not yet ported says so and points to it.

| Desktop, 1440 wide | Phone, 390 wide |
| --- | --- |
| ![Home in the specimen-dark look](img/dioxus-home-dark.png) | ![Home on a phone](img/dioxus-home-phone-dark.png) |

## Running it

```sh
cargo install dioxus-cli@0.7.12 --locked     # dx
cd app
dx serve --platform web --features fixture   # Home over the built-in log, at a pinned time
dx serve --platform desktop                   # needs KBL_LINK, below
cargo test --no-default-features --features desktop
```

The web build reads the view link from its own address, as the TypeScript page does:
`?gateway=wss://<gateway>/ws&room=...&token=<ID token>` (see [deploy.md](../deploy.md)). The desktop build reads
the same link from `KBL_LINK`. The `fixture` feature draws `app/fixtures/home.json` when the link names no
session; `node app/fixtures/make-home.mjs > app/fixtures/home.json` writes it. Desktop on Linux needs WebKitGTK
4.1, GTK 3, libsoup 3 and libxdo.

`dx` 0.7.12 warns that it is newer than the `dioxus` 0.7.10 crate; there is no 0.7.12 crate, and the two work
together.

## Layout of `app/`

- `model.rs`: the fold's rows, as serde structs.
- `board.rs`: the fold, and a snapshot of every row the page reads.
- `follow.rs`: the gateway protocol (join with `read`, read pages until one is empty, subscribe, resubscribe on a
  gap or `subscription_ended`, stop on a fatal code or a newer record format). No socket in it, so the tests
  drive it with plain messages.
- `net.rs`: the one platform seam. A WebSocket, a sleep, the clock and the opening link: the browser's own on
  the web, tokio and tungstenite on desktop and phones.
- `session.rs`: which gateway, room and token to use, with the TypeScript page's rules and storage key.
- `logic/`: ports of the page's pure modules (`home.ts`, `inbox.ts`, `views.ts`, the metrics and card helpers),
  with their tests.
- `app.rs`: the signals the page draws from and the task that feeds them.
- `ui/`: the shell and the views. `assets/tokens.css` is the design language's file as is; `assets/kbl.css` is
  KBL's components, built from the tokens and nothing else.

`app/` is its own Cargo workspace: the desktop renderer pulls in WebKitGTK and about 400 crates the rest of KBL
does not need, so `cargo test` at the root stays as it was. It gets its own CI job in the packaging part.

## Design calls

- **The specimen, not just the tokens.** The shell, nav, cards, hero gradients, chips, donut and gauge follow
  `specimen.html` class for class: the nav on the panel with magenta section labels and a violet bar on the
  current view, a 12-column grid of cards, at most two hero cards a page.
- **Home's two heroes** are the figures the page is about: the stage slowest to move (its oldest item past the
  stage's own p85), and the longest wait on a person. The stat cards are open work and default branches green.
- **Holding work back** (red default branches, root blockers) shows only when there is something to fix, with a
  red edge, ahead of the charts.
- **Oldest in each stage** is a bar per stage against that stage's p85, in the bar gradient, red once past; the
  tick is the p50. It carries the footer's sentence naming the slowest stage.
- **The donut** groups Proposed and Blocked as Other, as the specimen does; its counts are the flow strip's, so
  children nested under a root in the same stage are counted once.
- **Nav** shows only views that exist: Home, All work, Needs you, Blocked, Features. Metrics, Workers, Sources
  and Spend join it when their parts land, rather than as links to nothing.
- **No style attributes.** Sizes go in SVG attributes and colours in classes, so the page's `style-src` can stay
  `'self'`. Fonts load from `assets/fonts/fonts.css` beside the files.
- **Links keep working.** A TypeScript page's link opens the same view here (`?view=inbox` is Needs you; a list
  parameter opens All work), and the token is taken out of the address as soon as it is read.
- **What is moving, signed out.** The source-to-worker chain runs from the log alone, so the Match step shows as
  unknown until sign-in brings agent eligibility (part 3). Its counts are links that open All work on the same
  filter as the TypeScript page.
- **System** flags stale, silent and lagging sources and workers from the log. Spec freshness needs the tracker,
  so it joins with sign-in.
- **Aging work** draws each item as a dot in its stage's column, in tone colours (fine, past p50, past p85) with a
  shape for each tone, so the reading does not rest on colour. Dashed lines mark p50 and p85; the p50 label hides
  when the two lines are too close to read. At most 300 dots; the rest are counted in the note. On a phone the
  chart scrolls sideways rather than shrinking its dots.
- **Cumulative flow** stacks the last 14 days by stage, in the donut's colours, with Proposed and Blocked as Other.
  It waits for three days of history before drawing a shape.
- **Charts scale by `viewBox`** and fill their card, with no sizes in style attributes. Clicking a dot and the
  Metrics links wait for the item panel (part 5) and Metrics (part 7).
- **Light theme** waits: the tokens carry it, but the specimen is dark and the toggle comes with settings.

## Parts

1. Shell, tokens, log follow (gateway and built-in log), fold, Home: flow, holding back, waits, agents, stuck.
2. The rest of Home: what is moving, System, the aging and cumulative flow charts.
3. Sign-in and the tracker client; Home signed in (answer from Home, since last here, feature lights).
4. All work: list, filters, search, grouping, board, saved views, keys, palette.
5. The item panel and its actions and write dialogs.
6. Needs you, Blocked and the bulk bar.
7. Metrics, Spend, Prices, Workers and pools.
8. Sources, backfill and the triage queue.
9. Features: list, page, dialogs, graph.
10. Docs and the spec editor.
11. The model and API forms, the code view.
12. Desktop and phone packages, CI jobs, browser checks (axe, screenshots), light theme, CSP, and retiring the
    TypeScript page.
