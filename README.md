# SolidCraft connector

Brings assemblies from [SolidCraft](https://solidcraft.io) into
[Not Another Business System](https://github.com/notbs-org/core): the bill of materials with all its levels,
articles, drawings. Back come article numbers, prices, stock and delivery times.

It answers the questions between design and purchasing: *Which of these parts do we have already? What
does the conveyor cost when it gets a metre longer, and what do we have to order for it?*

![The connector beside the example conveyor](docs/bill-of-materials.png)

It is a small program on the designer's computer. NABS needs no extra service, SolidCraft no plugin, and
nothing in it needs AI.

## Install

You need `solidcraft-cli`, the command line program of SolidCraft 0.76 or newer
([download](https://github.com/tangency-labs/solidcraft/releases)),
a NABS with manufacturing switched on, and [Rust](https://rustup.rs) to build the connector:

```sh
cargo install --locked --git https://github.com/notbs-org/solidcraft-connector
```

## Connect

An administrator does this once in NABS:

1. Create a role with these permissions. Without the ones marked \* everything else still works.

   | For | Permissions |
   |---|---|
   | Bill of materials | `manufacturing.plan.read` `manufacturing.bom-revision.draft` |
   | Articles | `master-data.article.read` `master-data.article.register` `master-data.article.rename` `master-data.article-commercial.write` `master-data.article-unit-roles.write` |
   | Costs \* | `master-data.purchase-price.read` `master-data.partner.read` `inventory.reservation.read` |
   | Documents \* | `documents.upload` `documents.document.read` `documents.version.read` `documents.link.write` |

2. Under *Administration → API accesses* create an access with this role. The secret is shown once.

Then on the designer's computer:

```sh
solidcraft-connector connect --url https://erp.example.com --client-id api-…
```

It asks for the secret and keeps it in a file only you can read
([example](examples/connector.example.toml)). A NABS with a certificate of its own needs `--ca-file`.

## Use

```sh
solidcraft-connector open my-designs
```

opens the connector in the browser, for the designs in that folder. Save a design in SolidCraft, then:

1. **Bill of materials** shows every part, what is missing, and what an import would do. *Assign* finds an
   article or creates one and writes its number into the design. *Import as a draft* sends the assembly.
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
```

`--json` answers for scripts, `--language de` in German. Exit code 2 means a person has to settle something first.

## Try it with the example

[examples/](examples/) has a belt conveyor with frame, drive, rollers, sensors and fasteners in two lengths,
and made-up suppliers, prices and stock for a **test** NABS. The [walk-through](examples/README.md) takes ten steps.

## Good to know

- The connector reads the design as it was last saved. Close it in SolidCraft before assigning an article.
- An assigned number replaces a part number that SolidCraft works out from a formula, in every configuration.
- Prices, suppliers and names that NABS holds stay as they are. What goes where: [mapping](docs/mapping.md).
- Material costs are for purchased parts. NABS works out labour in the quotation, so a design comparison has none.
- STEP, DXF, GLB and `.sc` files stay beside the design. They are large, and NABS only needs drawing and picture.
- What would help from other repositories: [requirements](docs/requirements.md).

## Develop

[How it is built](docs/architecture.md) · [checks and rules](AGENTS.md) · [roadmap](ROADMAP.md) ·
[contributing](CONTRIBUTING.md)

SolidCraft is a trademark of its owner; this project is not part of it. Licensed under [Apache-2.0](LICENSE).
