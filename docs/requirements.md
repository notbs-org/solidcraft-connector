# What the connector needs from others

The connector works with NABS as it is. These are requests to the other repositories, most useful first: what is
missing, what the connector does meanwhile, and the smallest interface that would do. Nothing here is worked
around through a database or an internal interface.

## NABS Core

### 1. Costs of a structure that is not saved

`boms:import?dry_run=true` answers with one material total. It needs the permission to write drafts, has no
line costs, and gives the total of the stored draft when a person edits one.

*Meanwhile:* the total comes from the dry run; the lines show prices as stored in the article. While somebody
edits a draft there is no total.

*Needed:* a calculation that reads only, always of the structure that was sent:

```
POST /v1/manufacturing/boms:calculate
permissions: manufacturing.plan.read, master-data.article.read
body:        as for boms:import
answer:      as for GET /v1/manufacturing/explosions?include=costs
```

Without `master-data.purchase-price.read` prices are left out and `costs_withheld` is true, as there. An article NABS
does not know has no price. No labour: NABS keeps hours in the calculation of a quotation, not in the structure.

*Done when:* nothing is stored, a draft in work does not change the answer, and an access without
`manufacturing.bom-revision.draft` can ask.

### 2. The next article number

There is no way to ask for one.

*Meanwhile:* a person types the number.

*Needed:* a proposal that reserves nothing:

```
GET /v1/articles:next-sku?prefix=CV-MB-      permission: master-data.article.read
→ { "sku": "CV-MB-012" }                     one after the highest number with this prefix
```

*Done when:* the digits keep their width (`011` → `012`). Two people may get the same proposal; the second
registration is refused with the code from request 3.

### 3. A code for an article number that is taken

`409` from `POST /v1/articles:register` says so only in its text.

*Meanwhile:* the connector shows the text NABS sends, in English only.

*Needed:* `"code": "sku_exists"` in the problem answer. The contract allows such a member and Manufacturing
sends codes already; the shared `Problem` of the SDK has no field for it.

### 4. Net weight in the BOM import

Articles have `net_weight_kg`, but `boms:import` has no field for it.

*Meanwhile:* the weight is shown before the import and not sent.

*Needed:* optional `net_weight_kg` for a node and for the top article, filled only where the article has none, otherwise a
conflict like the purchase price. Filling it must not decide the kind of an article.

### 5. A ready-made role

*Meanwhile:* an administrator picks the permissions from the [README](../README.md#connect).

*Needed:* a role "CAD connector" with these permissions. It releases nothing.

### Not needed

- **CAD files in NABS.** STEP, GLB, DXF and `.sc` files are large and belong in the project folder. Drawings as PDF and a
  picture at the article are enough, and work today.
- **Fields for material and finish.** Articles have classes and attributes for this.
- **Labour in the comparison.** See request 1.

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
