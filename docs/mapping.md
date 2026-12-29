# What goes where

SolidCraft owns the engineering facts, NABS the commercial ones. Neither overwrites the other.

| In SolidCraft | In NABS | Rule |
|---|---|---|
| Part number | Article number (SKU) | Capitals, digits, hyphens: `ISO 4762 M6x20` → `ISO-4762-M6X20`. At most 32 characters. Missing: the import waits. |
| Description, else component name | Article name | Only for new articles. A different name in NABS stays and is shown. |
| Count in the assembly above (`each`) | Quantity of the BOM line, in `EA` | Not the total (`count`): NABS multiplies through the levels itself. |
| Bill of materials quantity in mm | Quantity of the BOM line, in `M` | Whole millimetres. The article must be counted in metres in NABS. |
| Revision of an assembly | CAD revision of the BOM draft | NABS numbers its own revisions when a person releases. |
| Free property `Drawing number` or `Zeichnungsnummer` | Drawing number of the BOM draft | For the design itself: `drawing_number` under the key `org.notbs.article` in its properties. |
| Revision and drawing number of a single part | Import report | The drawing itself is kept with the article. |
| Mass | Net weight in kg | To the gram, for one piece or one metre. Only where the article has a kind and no weight; a different weight in NABS stays and is shown. |
| Material, finish | – | Shown before the import; SolidCraft's material `Default` counts as none. The import has no field for them. |
| Free properties `Klasse` or `Class`, and one per attribute by its exact name | Class and attributes of the article | Both ways, on a click. See below. |
| – | Purchase price, supplier, lead time, stock | Read only. Never sent. |

## Which rows count

| SolidCraft type | In the import |
|---|---|
| normal, with parts inside | Assembly with its own bill of materials |
| normal, without | Article |
| inseparable (welded, glued) | Assembly: what is inside is needed to make it |
| purchased | One article; what is inside is left out |
| phantom | Left out; what it holds counts one level up |
| reference, suppressed | Left out |

SolidCraft applies the last four itself; the connector asks for them once more only for inseparable
assemblies, which SolidCraft lists as one row.

## What stops an import

- A part without a part number, or with one that is too long.
- One part number on parts that differ in contents, mass, revision or unit. NABS would add them up.
- Two part numbers that become the same article number, such as `AB 1` and `AB-1`.
- A quantity SolidCraft cannot work out.
- A draft in NABS that a person has edited.

Two names for one part number are only a note: the first one is used.

## Which weight counts

An assembly weighs what SolidCraft measures for it with everything inside. A part without a body or without a
material has no weight, and then neither has any assembly around it: the sum would be too low. The preview names
these parts. A bought part weighs what its model weighs; where the model is only a shape, type the real mass in SolidCraft or
the weight in NABS.

## Attributes

NABS defines classes and their attributes under *Master data → Article classes*. In SolidCraft an attribute is a free
property with the same name on every component with that article number.

- Text, whole number, yes or no, one or several of a list, a number with a unit: `12,5`, `12.5` and `12.5 kg` are the
  same. Another unit is refused, not converted.
- NABS keeps the class of an article for good. Its required attributes have to be filled before the first sending.
- Other free properties in SolidCraft stay as they are and are not sent.

## The reference in the design

Assigning an article writes its number as the part number, and beside it under `org.notbs.article`:

```json
{ "sku": "CV-RL-400", "id": "6f1d0e62-3b6c-4a55-9b0e-4d0a8a1c7e10" }
```

The ID stays the same when an article is renamed. A part number that SolidCraft works out by a formula, such as
`CV-FR-{length}`, becomes this one number for every configuration: type a new formula in SolidCraft instead. Everything else in the design stays as it is.
