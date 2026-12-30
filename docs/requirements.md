# What the connector needs from others

The connector works with NABS as it is. These are requests to the other repositories, most useful first: what is
missing, what the connector does meanwhile, and the smallest interface that would do. Nothing here is worked
around through a database or an internal interface.

## NABS Core

### Delivery day and replacements with the role Engineering

The role *Engineering* may not ask when parts could be there, nor which article replaces another:
`POST /v1/procurement/delivery-date-proposal` needs `procurement.purchase-order.read`, and
`GET /v1/articles/{id}/substitutions` needs `master-data.article-substitution.read`.

*Meanwhile:* an administrator makes a role with both and gives it to the API access as well. Without it the panel
shows the longest delivery time, and warns without naming the replacement.

*Needed:* `master-data.article-substitution.read` in the predefined role. For the day, either
`procurement.purchase-order.read` there too, or, as designers need no purchase orders, an answer without
order numbers and suppliers for callers that lack it.

*Done when:* an access with only *Engineering* gets both answers.

### Costs of a structure that is not saved

Not planned in NABS for now.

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

### Not needed

- **CAD files in NABS.** STEP, GLB, DXF and `.sc` files are large and belong in the project folder. Drawings as PDF and a
  picture at the article are enough, and work today.
- **Fields for material and finish.** Articles have classes and attributes for this.
- **Labour in the comparison.** See above.

## NABS SDK

A small client for programs outside the services: token from an API access, company headers, retries with an
idempotency key, problem answers as typed errors. `src/nabs.rs` is written so that it could become that. Worth it
with the second program that needs it.

## NABS Platform

Nothing.

## SolidCraft

Wishes, not conditions:

- Letting a program connect without calling it an AI agent: the switch the panel needs is named *Let AI agents connect*.
- Panel tables with wider or movable columns, and a list of allowed values in a form that is opened with `forms.open`.
- `components` and `properties` also in nested rows of `assembly.bom`. The connector asks for them part by part today.
- Which bodies are sheet metal, for example in `model.body_features`. The connector goes by the feature name `Flange` today.
- Free properties, such as a drawing number, for the design itself and not only for its components.
