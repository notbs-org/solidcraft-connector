# What the connector needs from others

Each entry says what is missing, what the connector does meanwhile, and the smallest interface that would do.
Nothing here is worked around through a database or an internal interface.

## NABS Core

### 1. CAD files as documents

`POST /v1/documents/uploads` accepts PDF, PNG, JPEG, SVG, text and mail files. STEP, DXF, GLB and `.sc` are refused.

*Meanwhile:* they are written to a folder beside the design.

*Needed:* the media types `model/step`, `image/vnd.dxf`, `model/gltf-binary` and, for native files, one
type for "original CAD file" that is only ever downloaded. A category `cad_model` beside `drawing`. A size limit of its
own: the default of 5 MiB for uploads is small for a STEP file of an assembly.

### 2. Costs of a structure that is not saved

`boms:import?dry_run=true` answers with one material total. It needs the permission to write drafts, has no
line costs, no labour, and gives the total of the stored draft when a person edits one.

*Meanwhile:* the total comes from the dry run; the lines show prices as stored in the article.

*Needed:* a read-only calculation that takes the body of the import:

```
POST /v1/manufacturing/boms:calculate      permission: manufacturing.plan.read
{ "quantity": "1", …the body of boms:import… }
→ { "material": Money|null, "labour": Money|null, "total": Money|null,
    "lines": [{ "sku", "quantity", "unit", "unit_cost": Money|null, "cost": Money|null,
                "supplier", "lead_time_days", "available", "missing": ["price", "supplier"] }],
    "earliest_delivery": date|null }
```

Labour as in the quotation calculation. With this the connector could drop its requests per article.

### 3. Engineering facts in the BOM import

A node has no field for whether a part is made or bought, for material, finish or net weight. Every part without
contents becomes `bought_in_part`, also a bracket the company bends itself. Drawing number and CAD revision
of a single part are kept in the import report only.

*Meanwhile:* they are shown before the import.

*Needed:* optional `procurement` (`made`, `bought`), `net_weight_kg`, `material`, `surface` for a node, filled only
where NABS has nothing, reported as a conflict otherwise. Drawing number and CAD revision readable at the article.

### 4. The next article number

There is no way to ask for one.

*Meanwhile:* a person types the number.

*Needed:* `POST /v1/articles:register` without `sku`, or with `sku_series`, that answers with the number it gave.

### 5. Smaller ones

- `409` from `POST /v1/articles:register` has no `code`; every other refusal has one.
- A ready-made role "CAD connector" with the permissions in the [README](../README.md#connect).

## NABS UI

A 3D view in the article, once GLB files can be documents. The connector already writes one GLB per assembly.
`<model-viewer>` or three.js can show it; loaded only when opened, with the drawing picture as the alternative.

## NABS SDK

A small client for programs outside the services: token from an API access, company headers, retries with an
idempotency key, problem answers as typed errors. `src/nabs.rs` is written so that it could become that. Worth it
with the second program that needs it.

## NABS Platform

Nothing.

## SolidCraft

Wishes, not conditions:

- Network access for plugins with a permission the user grants, or a way to talk to a local program. That is
  what a panel inside SolidCraft waits for.
- `components` and `properties` also in nested rows of `assembly.bom`. The connector asks for them part by part today.
- Which bodies are sheet metal, for example in `model.body_features`. The connector goes by the feature name `Flange` today.
- Free properties, such as a drawing number, for the design itself and not only for its components.
