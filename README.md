# SolidCraft connector

Brings assemblies from [SolidCraft](https://solidcraft.io) into
[Not Another Business System](https://github.com/notbs-org/core): the bill of materials with all its levels,
articles, drawings. Back come article numbers, prices, stock and delivery times, shown inside SolidCraft while you
design. Article attributes can be kept up on either side.

It answers the questions between design and purchasing: *Which of these parts do we have already? What
does the conveyor cost when it gets a metre longer, and what do we have to order for it?*

![Prices and stock from NABS beside the example conveyor](docs/panel.png)

It is a small program on the designer's computer. NABS needs no extra service, and nothing in it needs AI.

## Install

You need NABS 2026.12.29.3 or newer with manufacturing switched on, and `solidcraft-cli`, the command line program of
SolidCraft 0.76 or newer ([download](https://github.com/tangency-labs/solidcraft/releases)). The panel inside
SolidCraft needs 0.77.

Then fetch the connector in a terminal. Linux (x86-64):

```sh
curl -fL https://github.com/notbs-org/solidcraft-connector/releases/latest/download/solidcraft-connector-linux-x86_64.tar.gz | tar -xz
```

macOS:

```sh
curl -fL https://github.com/notbs-org/solidcraft-connector/releases/latest/download/solidcraft-connector-macos.tar.gz | tar -xz
```

Windows:

```powershell
curl.exe -fLO https://github.com/notbs-org/solidcraft-connector/releases/latest/download/solidcraft-connector-windows-x86_64.zip
tar -xf solidcraft-connector-windows-x86_64.zip
```

The program is alone in the new folder and needs no installation; put it on your `PATH`. It is not signed: fetched with a
browser instead, macOS and Windows warn before the first start. With [Rust](https://rustup.rs) you can also build it:
`cargo install --locked --git https://github.com/notbs-org/solidcraft-connector`.

## Connect

An administrator does this once in NABS:

Under *Administration → API accesses* create an access with the role *Engineering* (German: *Konstruktion*). The
secret is shown once. The role can prepare drafts and cannot release them.

Then on the designer's computer:

```sh
solidcraft-connector connect --url https://erp.example.com --client-id api-…
```

It asks for the secret and keeps it in a file only you can read
([example](examples/connector.example.toml)). A NABS with a certificate of its own needs `--ca-file`.

Two things in the panel need rights the role does not have: the day all parts are there needs *View purchase orders*
(*Bestellungen ansehen*), the approved replacement of an article *View replacement articles* (*Ersatzartikel ansehen*).
Make a role with both and give it to the access as well. Without it the panel shows the longest delivery time and only
warns. Before NABS 2026.12.30.7, sending attributes needs *Classify articles* (*Artikel klassifizieren*) in the same way.

## In SolidCraft, while you design

Once in SolidCraft: *Preferences → Assistant → Agents through MCP → Let AI agents connect*. It opens SolidCraft to
programs on this computer that run as you; no AI is involved. Then:

```sh
solidcraft-connector live
```

asks once before it adds the panel *NABS* to SolidCraft, and keeps it up to date until you stop it.

- **Parts** shows price, free stock and quantity needed of every article, and the material cost of the whole design.
  Add or remove a part and the numbers follow at once. News from NABS arrive within half a minute, or with *Refresh*.
  It also names the day everything could be there if it were ordered today, and which part comes last. ⚠ marks an
  article that is being phased out, obsolete or blocked in NABS.
- **Alternatives** shows what NABS already has for the part you picked, also for a new part without a number: the
  approved replacement first (★), then articles with a similar name, those in stock before the others. *Take this
  article* enters its number into the design. The shape in the model stays, so compare it.
- **Attributes** shows those of the article you picked, SolidCraft beside NABS: ✓ same, ≠ different, ✗ not allowed.
  Double-click one to edit it. *Send to NABS* and *Take from NABS* bring all attributes of the article across.

[![The same article in SolidCraft and in NABS, with one attribute that differs](docs/live.png)](docs/live.mp4)

*[Video, 76 seconds](docs/live.mp4): a price changes, and attributes go both ways. The screens are in German.*

[![SolidCraft and NABS side by side, with the same attributes on both sides](docs/alternatives.png)](docs/alternatives.mp4)

*[Video, 89 seconds](docs/alternatives.mp4): SolidCraft and NABS side by side. Purchasing phases out a gearbox, SolidCraft
warns and takes the replacement, and a changed attribute goes back to NABS.*

In SolidCraft the attributes are free properties of the component, saved with the design. Nothing crosses by itself.

![Attributes of an article on both sides](docs/attributes.png)

## In the browser

```sh
solidcraft-connector open my-designs
```

opens the connector in the browser, for the designs in that folder. Save a design in SolidCraft, then:

1. **Bill of materials** shows every part, what is missing, and what an import would do. *Assign* finds an
   article, or creates one with the next free number, and writes the number into the design. *Import as a draft* sends the assembly.
2. **Compare** shows where the design and NABS differ, down to the line.
3. **Costs & stock** shows prices, suppliers, delivery times and stock, and what another configuration or
   length changes.
4. **Documents** writes the drawings as PDF, a picture, STEP, GLB and flat patterns as DXF beside the design,
   and keeps drawings and picture with the article in NABS.

![What a conveyor of 3000 mm costs more than one of 2000 mm](docs/costs.png)

A person then releases the drafts in NABS. The connector cannot.

The same from the command line:

```sh
solidcraft-connector preview conveyor.sc
solidcraft-connector import conveyor.sc
solidcraft-connector compare conveyor.sc
solidcraft-connector costs conveyor.sc --configuration "2000 mm" --then-configuration "3000 mm"
solidcraft-connector documents conveyor.sc
solidcraft-connector assign conveyor.sc "Motor bracket" CV-MB-010
solidcraft-connector next-number CV-MB-
```

`--json` answers for scripts, `--language de` in German. Exit code 2 means a person has to settle something first.

## Try it with the example

[examples/](examples/) has a belt conveyor with frame, drive, rollers, sensors and fasteners in two lengths,
and made-up suppliers, prices and stock for a **test** NABS. The [walk-through](examples/README.md) takes ten steps.

## Good to know

- Except for `live`, the connector reads the design as it was last saved. Close it in SolidCraft before assigning an article.
- An assigned number replaces a part number that SolidCraft works out from a formula, in every configuration.
- Prices, suppliers, names and weights that NABS holds stay as they are. What goes where: [mapping](docs/mapping.md).
- NABS takes the weight of an article once somebody has chosen its kind there. New articles have none: choose it,
  then import again.
- Material costs are for purchased parts. NABS works out labour in the quotation, so a design comparison has none.
- STEP, DXF, GLB and `.sc` files stay beside the design. They are large, and NABS only needs drawing and picture.
- What would help from other repositories: [requirements](docs/requirements.md).

## Develop

[How it is built](docs/architecture.md) · [checks and rules](AGENTS.md) · [roadmap](ROADMAP.md) ·
[contributing](CONTRIBUTING.md)

SolidCraft is a trademark of its owner; this project is not part of it. Licensed under [Apache-2.0](LICENSE).
