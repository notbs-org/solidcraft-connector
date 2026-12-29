# Architecture

One program runs on the computer of the person who designs. It asks SolidCraft what is in a design
and NABS what it holds, shows the difference and, after a yes, sends it.

```
design.sc ── solidcraft-cli ──▶ solidcraft.rs ──▶ cad.rs ──▶ mapping.rs ──▶ sync.rs ──▶ nabs.rs ──▶ NABS
                                   reads,           what any     article         preview,      HTTP API,
                                   writes the       CAD system   numbers,        import,       sign-in,
                                   article number   can say      quantities      compare       retries
```

| Module | Task |
|---|---|
| `solidcraft.rs` | Runs `solidcraft-cli`, reads the bill of materials, writes an article number into a design |
| `cad.rs` | The neutral assembly: part, amount, revision, material. Every CAD reader ends here |
| `mapping.rs` | Article numbers, quantities per parent, and what a person has to settle first |
| `nabs.rs` | Sign-in with an API access, requests, retries, typed errors |
| `sync.rs` | Preview, import, comparison, where-used |
| `costs.rs` | Prices, stock and delivery times, and what a design change does to them |
| `documents.rs` | Writes drawings and models, keeps drawings and pictures in NABS |
| `config.rs` | Settings and API access, readable only by the user |
| `main.rs`, `web.rs` | Command line and the window in the browser, both on the functions above |

## Why a program beside SolidCraft

| Way | Result |
|---|---|
| Plugin inside SolidCraft | Not possible today. Plugins run in a sandbox that refuses network access, so a plugin cannot reach NABS. |
| Service in NABS | Would have to be installed and run by everyone, for something that happens at the designer's desk. |
| **Program using `solidcraft-cli`** | **Chosen.** Supported by SolidCraft for other programs, works with SolidCraft closed, on Windows, macOS and Linux, and in scripts. |
| MCP server of SolidCraft | Could reach the design that is open right now. Kept for later, see the [roadmap](../ROADMAP.md): the connector has to work without it. |

The price of this choice: the connector reads the design **as last saved**, and an article number
can only be written while the design is closed in SolidCraft.

## How it stays safe

- **Nothing twice.** One yes has one key (`Idempotency-Key`). When the answer gets lost, the request
  goes out again with the same key and NABS answers with the first report. The import is all or
  nothing in NABS, so there is no half import to clean up.
- **Nothing silently.** NABS fills only empty facts and creates only drafts. What it holds
  differently is shown and kept. A draft that a person edits blocks the import.
- **What was seen is what is sent.** The window compares the design with the preview before it
  imports; a design saved in between has to be looked at again.
- **Never half a file.** An article number is written into a copy that replaces the design whole. If
  the design was saved meanwhile, nothing happens.
- **Only this computer.** The window listens on `127.0.0.1`, on a new port with a new token each
  time, and takes only designs from the folder it was started for. The secret of the API access
  never reaches the page.

## Another CAD system

A reader for FreeCAD, Inventor or an electrical tool fills `cad::Assembly` and gets everything from
`mapping.rs` on. There is no plugin interface for this: it will be drawn when the second reader exists.
