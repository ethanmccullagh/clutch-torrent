# Restructure plan: context in folder notes

Tracked as C7 in `docs/ROADMAP.md`. Delete this file once the restructure is done.

## Goal

A coding agent should load only the context for the code it is working on.

- Each folder with code gets a small `CLAUDE.md`. Claude Code loads it the first time it reads a
  file in that folder.
- The root `CLAUDE.md` keeps only what applies everywhere.
- Code comments drop to the minimum. Rules and traps move to the folder note.
- Big files split by topic, so each topic has a folder and a small note.

Behaviour doesn't change. Every phase is a refactor that passes the full test suite.

## Rules for folder notes

- File name `CLAUDE.md`, in the folder it describes. Aim for 20–60 lines. If a note grows past
  that, the folder probably needs splitting.
- Content, in this order:
  1. One or two lines on what the folder is for.
  2. Its files, one line each. This replaces `docs/STRUCTURE.md`.
  3. Rules and traps: what an agent would get wrong without being told, and why.
- Leave out what the code already shows: signatures, the steps a function takes, history.
- Every rule has exactly one home, the deepest folder it applies to. A rule that spans folders
  (e.g. the kill switch: bridge + app) lives in the folder that owns it. The other folder gets a
  one-line pointer (`Kill switch: see desktop/src-tauri/src/bridge/CLAUDE.md`).
- A change that breaks a rule in a note updates the note in the same change. This rule goes in
  the root `CLAUDE.md`.

## Rules for comments

- Delete comments that restate the code. Where the name was the reason for the comment, rename
  instead.
- A rule or trap that applies to more than one line moves to the folder note.
- Keep a comment only where its reason is tied to one exact line and would be lost anywhere else:
  a workaround, a non-obvious constant, a `shortcut:` marker. Keep it to one line.
- Keep doc comments (`///`) only on public items that other crates or folders call, and only when
  the name and types aren't enough.
- Tests: the test name says what it checks. Keep a comment only for a non-obvious setup reason
  (e.g. why a test must run before another).

## Target layout

Notes are marked `*`. Unchanged folders are left out.

```
CLAUDE.md*                     everywhere: what the project is, build/test commands, working
                               with me, test safety (one tunnel per key), note and comment rules
docs/
  ROADMAP.md                   stays: the issue tracker
  PACKET_FLOW.md               stays: one cross-cutting explainer, linked from the bridge note
  DEVELOPMENT.md               stays, shorter: setup and release steps for humans
  STRUCTURE.md                 deleted: replaced by the file lists in the notes
bridge/
  CLAUDE.md*                   the bridge crate, CLI, Proton server quirks
  src/
    engine/CLAUDE.md*          engine rules (event-driven, IPv4 only, no host DNS, Kind checks,
                               read channel, UDP_PACKETS, ICMP idents, port picking)
    tests/CLAUDE.md*           tunnel sharing, name order, targets, NAT-PMP mappings, no Close
desktop/
  src-tauri/src/
    CLAUDE.md*                 app overview, how the modules fit together
    main.rs                    AppState, startup, command registration        (done)
    settings.rs                Settings, write_atomically, settings commands  (done)
    vpn.rs                     BridgeSlot, connect/disconnect, keep_connected, status (done)
    profiles.rs                profiles and keys, import/delete commands      (done)
    uploads.rs                 unchanged
    torrents.rs + torrents/    Engine and Route; settings, session options, add/preview,
                               torrent commands, tests                        (done)
      CLAUDE.md*               routes, port forwarding restarts, sessions never overlap
  ui/
    CLAUDE.md*                 no npm, window.__TAURI__, CSS variables only, CSP, themes
    js/                        main.js split by section, classic scripts in order (done)
    css/                       styles.css split by section, in order          (done)
  mock/CLAUDE.md*              what the UI mock is and how it fakes the backend
scripts/CLAUDE.md*             what each script does
```

## Phases

Each phase ends at a point where you can commit (the user commits, not the agent), and `cargo test` and `cargo test -p clutch` pass after it.
The suite uses the real tunnel, so never run it with the app open. Phases 1–2 change only notes
and comments. Phases 3–4 move code.

### Phase 1: notes for the folders that already exist

Done. Notes are `CLAUDE.md` (they load automatically). The app's note is
`desktop/src-tauri/CLAUDE.md`, covering its config too; the VPN rules live there, as `vpn.rs` is
one file. Module docs and comments whose rule moved into a note were deleted.

1. Write `bridge/CLAUDE.md`, `bridge/src/engine/CLAUDE.md`, `bridge/src/tests/CLAUDE.md`,
   `desktop/src-tauri/src/CLAUDE.md`, `desktop/ui/CLAUDE.md`, `desktop/mock/CLAUDE.md` and
   `scripts/CLAUDE.md`.
2. Move each section of the root `CLAUDE.md` to its home:

   | Root section today | Goes to |
   |---|---|
   | Working with me, Build | root (stays) |
   | Clutch: VPN mode, kill switch, port forwarding, routes, `Bridge::start` errors | `desktop/src-tauri/src/CLAUDE.md` for now, then moved in phase 3 |
   | Clutch: Frontend | `desktop/ui/CLAUDE.md` |
   | Tests: one tunnel per key, never alongside the app | root (stays: it protects the VPN session everywhere) |
   | Tests: order, targets, NAT-PMP, no Close | `bridge/src/tests/CLAUDE.md` |
   | Engine | `bridge/src/engine/CLAUDE.md` (the port forwarding part goes to `bridge/CLAUDE.md`) |
   | Proton server quirks | `bridge/CLAUDE.md` |

3. Move the file lists from `docs/STRUCTURE.md` into the notes, then delete it. Update the links
   to it in README.md and DEVELOPMENT.md.
4. Check: the root `CLAUDE.md` is under about 40 lines, and every rule from the old root file is
   in exactly one note (diff the old file against the notes by hand).

### Phase 2: comments in the bridge

Done, along with step 4 of phases 3 and 4. Rule and trap comments stayed in place, shortened,
until phase 1 moves them into the notes.

About 160 comment lines in 1,600 lines of code.

1. Go file by file through `bridge/src`, applying the comment rules. A rule found in a comment goes
   to the folder note.
2. Done: the commented-out `println!`s in `wireguard.rs` (part of C3) are gone.
3. Check: `cargo test`, `cargo clippy`.

The bridge goes first because it is already split into folders, so the method can be tried
without also moving code.

### Phase 3: split and clean the app backend

Moves done (steps 1–2). Commands live with their topic instead of a `commands/` folder, and
the VPN code is `vpn.rs` (not `bridge.rs`, which reads like the bridge crate). Visibility is
`pub`, like the existing modules (one binary crate, so `pub` is crate-wide).

`main.rs` is 1,517 lines (about 200 of them tests) and `torrents.rs` is 1,209 (about 700 of them
tests).

1. Split `main.rs` by topic:
   - `settings.rs`: `Settings`, `write_atomically`.
   - `bridge.rs` + `bridge/`: `BridgeSlot`, `connect`, `disconnect`, `keep_connected`,
     `follow_forwarded_port`, `Status`/`connection_state`.
   - `commands/`: the `#[tauri::command]` functions grouped by settings, profiles and torrents,
     with the view structs they return.
   - `main.rs` keeps `AppState`, `main()` and command registration.
2. Split `torrents.rs` into `torrents.rs` (`Engine`, `Route`) and `torrents/` (settings,
   session options, add/preview). Move its tests next to what they test.
3. Move the app rules from `desktop/src-tauri/src/CLAUDE.md` into `bridge/CLAUDE.md` and
   `torrents/CLAUDE.md`.
4. Apply the comment rules to every file (about 350 comment lines today).
5. Moved items keep their visibility as narrow as possible (`pub(crate)`, not `pub`). Error
   handling and validation move with the code unchanged.
6. Check: `cargo test -p clutch`, `cargo clippy -p clutch`, and `cargo tauri dev` starts and
   connects.

Stop after the moves (1–2) so the user can commit them before the comment work (4); move-only
commits are easy to review.

### Phase 4: split and clean the frontend

Moves done (steps 1, 2 and 4). They stayed classic scripts, not ES modules: no code changed, and
the files share one global scope in their old order. A function one file calls while loading
must be in that file or an earlier one (functions are hoisted only within their own file).

`main.js` is 1,294 lines and `styles.css` is 1,273.

1. Split `main.js` along its existing `// ---- Section ----` markers into files under `js/`:
   list, toolbar, details, snackbar, dialogs, categories, settings, and shared helpers (format,
   `element`, `icon`, `dropdown`). Load them with `<script type="module">` from `index.html`.
   The CSP already allows `'self'` scripts. Check it allows modules.
2. Split `styles.css` the same way under `css/`, keeping the theme variables in one file loaded
   first.
3. Apply the comment rules. The data-shape comments (e.g. the torrent entry fields) go to
   `desktop/ui/CLAUDE.md`.
4. Update `desktop/mock` if it depends on file names.
5. Check by hand: the app and the UI mock (`scripts/ui-mock.sh`) in light and dark themes: add a
   torrent, details panel, categories, settings.

### Phase 5: tidy up

1. Shorten `docs/DEVELOPMENT.md` to what humans need. Rules an agent needs are already in notes.
2. Read every note once more, all together, for duplicates and stale lines.
3. Delete C7 from ROADMAP and this file, and tell the user the change finishes C7.

## Not changing

- `vendor/rqbit`: it is its own repo with its own `CLAUDE.md`.
- The crate names (`clutch`, `native`) and the workspace layout.
- `docs/ROADMAP.md` stays the only issue tracker. Notes hold rules, not tasks.
- `README.md` stays the user-facing description.

## Risks

- **Notes drift from the code.** Comments sit beside the code, but notes are out of sight. The
  root rule that changes update their note, and a re-read in reviews, are the only guards.
- **Large move diffs hide mistakes.** Keep moves separate from edits, and run the full suite after
  each move.
- **The frontend has no automated tests.** Phase 4 depends on the hand check. Do it with the mock
  first, then the real app.
- **Rules lost while moving.** The phase 1 check (every old rule in exactly one note) is what
  catches this.

## Open questions

- Should doc comments (`///`) on the bridge's public API stay for `cargo doc`, or go too?
