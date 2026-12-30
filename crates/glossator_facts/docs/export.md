# The exported JSON document

The export turns checked fact files into one JSON document. Programs that print facts read this document, so they never parse a fact file, a number, or the marks in a note. A Typst datasheet, a Python plugin for a documentation site, and a site generator can all use the same file.

This page describes version 1 of the document, field by field.

## What you can rely on

- **Every field is always there.** A field without content holds `null`, an empty list, or an empty string, as its table says.
- **The same files give the same bytes.** The document has no time stamp and no absolute path. Items keep the order of the fact files.
- **A document has no errors in it.** Facts with problems are not exported at all.
- **The version says which fields exist.** Compare `version` with the number your program was written for, and stop if it differs.

The text is UTF-8, indented by two spaces, and ends with a line break.

## The document

| Field | Type | Content |
|---|---|---|
| `version` | integer | The version of this format, `1` |
| `product` | string | The product the facts are about |
| `rev` | string | The revision of the product |
| `inputs` | object | The fact files the document was made from |
| `items` | list | Groups and tables, in file order |

All fact files of one export name the same product and the same revision. If they differ, there is no document.

### The input files

| Field | Type | Content |
|---|---|---|
| `sha256` | string | A SHA-256 hash over all fact files, as 64 lower case hex digits |
| `files` | list of strings | The names of the files, in the order they were read |

A file is named from the deepest folder that all fact files share, with `/` between the parts. A single file has only its own name. The names are therefore the same on every machine.

You can recompute the hash to see whether a document is still current. For each file in order, add the length of its name in bytes as decimal text, a colon, and the name. Then add the length of its content, a colon, and the content:

```python
import hashlib
from pathlib import Path


def inputs_hash(folder: Path, files: list[str]) -> str:
    sha = hashlib.sha256()
    for name in files:
        for part in (name.encode(), (folder / name).read_bytes()):
            sha.update(b"%d:" % len(part) + part)
    return sha.hexdigest()
```

## Groups, tables, facts, and rows

An item of the list `items` is a group or a table. Its field `kind` says which.

A group has these fields:

| Field | Type | Content |
|---|---|---|
| `kind` | string | `group` |
| `id` | string | The id, such as `abs` |
| `label` | string | The heading |
| `facts` | list | The facts |

A table has these fields:

| Field | Type | Content |
|---|---|---|
| `kind` | string | `table` |
| `id` | string | The id, such as `j701` |
| `label` | string | The heading |
| `columns` | list | The columns |
| `rows` | list | The rows |

Groups, tables, facts, and rows also have the four fields `status`, `conditions`, `sources`, and `notes`. The section "Status, conditions, sources, and notes" describes them.

A label is plain text. A document in another language keeps its own labels and finds them by `id`.

### A fact

| Field | Type | Content |
|---|---|---|
| `id` | string | The whole id, such as `abs.vbus` |
| `name` | string | The last part of the id, such as `vbus` |
| `label` | string | What the fact is called |
| `form` | string | `limits`, `value`, or `text` |
| `unit` | string or `null` | The unit of the fact's numbers, or `null` for a text |
| `unsettled` | boolean | Whether the number is written but not decided |
| `min`, `typ`, `max` | limit or `null` | The limits, for the form `limits` |
| `value` | quantity or `null` | The quantity, for the form `value` |
| `text` | text or `null` | The text, for the form `text` |

The form tells you which fields to read. All fields of the other two forms are `null`.

### Empty, owed, and unsettled

Three situations look similar in a table but mean different things:

| Situation | In the document | Meaning |
|---|---|---|
| Empty | `"min": null` | Nothing is stated, so the table cell stays empty |
| Owed | `"min": {"state": "tbd", "unit": "V"}` | The value is still to be determined |
| Unsettled | `"unsettled": true` on the fact | A number is written, but it can still change |

Everything a fact or a cell states therefore has a field `state`. It is `given` when the content follows in the same object, and `tbd` when it is owed. An owed number has the unit it will be given in. For an owed text, `unit` is `null`.

### A column

| Field | Type | Content |
|---|---|---|
| `name` | string | The name of the column |
| `heading` | string | The header text; the name if the file gives no other |
| `type` | string | `text`, `integer`, `value`, or `one-of` |
| `words` | list of strings | The allowed words of a `one-of` column; otherwise empty |
| `optional` | boolean | Whether a row may leave the cell out |
| `unit` | string or `null` | The unit of the cells that are owed, if the file gives one |

### A row

| Field | Type | Content |
|---|---|---|
| `id` | string | The whole id, such as `j701.h0` |
| `name` | string | The last part of the id, such as `h0` |
| `cells` | list | One entry per column, in the order of the columns |

A cell is `null` if the row leaves it out, and `{"state": "tbd", "unit": ...}` if it is owed. Any other cell has `"state": "given"`, the `type` of its column, and the content for that type:

| `type` | Further fields |
|---|---|
| `text` | `text` and `spans`, as in the section "Texts" |
| `integer` | `value`, a JSON integer of at most 64 bits |
| `value` | The fields of a quantity |
| `one-of` | `word`, one of the column's `words` |

## Numbers

A number is an object with four fields:

| Field | Type | Content |
|---|---|---|
| `decimal` | string | The number in the unit shown |
| `rounded` | boolean | Whether `decimal` is rounded |
| `unit` | string | The unit shown, or an empty string for a plain number |
| `si` | string | The exact value in SI units without a prefix |

Numbers are strings because a JSON number usually becomes a binary floating-point number, and `0.3` has no exact binary form. In `decimal` and `si`, a minus is the ASCII character `-`. Replace it with `−` for print.

A very small or very large number is written with an exponent, such as `1.5e-30`. In Python, `decimal.Decimal` reads both notations.

`si` is for calculations and comparisons, because it does not depend on the unit that was chosen for reading. For `22 kV` it is `22000`, for `-40 °C` it is `233.15` in kelvins, and for `10 %` it is `0.1`. Masses are in kilograms. Amounts of data are in bits.

Some numbers have no finite decimal, such as one third. `si` is then a fraction, `1/3`, and stays exact. If this happens to the number in the unit shown, `decimal` is the nearest floating-point number and `rounded` is `true`. In Python, `fractions.Fraction` reads decimals and fractions.

Units are written with symbols and superscripts, as in `kΩ`, `m²`, and `mV/µs`.

### A limit

Each of `min`, `typ`, and `max` is a number with two more fields:

| Field | Type | Content |
|---|---|---|
| `state` | string | `given` |
| `conditions` | list | The conditions written in the number itself |

All limits of a fact use the same unit, so a table can have one unit column. If a fact file states `900 mV` and `1.1 V`, the document has `0.9` and `1.1` with the unit `V`.

### A quantity

A quantity can be more than one number: a range, a tolerance, or a limit on one side. It appears as the `value` of a fact, in a cell, and in a condition. In a fact or a cell it also has the field `state`.

| Field | Type | Content |
|---|---|---|
| `text` | string | The quantity in its canonical notation, without conditions |
| `unit` | string | The unit shown, or an empty string for a plain number |
| `written` | string | The notation, from the table below |
| `min`, `max` | number or `null` | The two ends; `null` means that there is no limit on that side |
| `nominal` | number or `null` | The middle of a tolerance |
| `minus`, `plus` | width or `null` | The two sides of a tolerance |
| `typ` | number or `null` | The typical value |
| `alternatives` | list | The ranges of a union; otherwise empty |
| `conditions` | list | The conditions written in the quantity itself |

`written` keeps the notation of the fact file, so that a table can print `±6` and not `−6` to `6`:

| `written` | Example | How to print it |
|---|---|---|
| `single` | `22 V` | `min`, which equals `max` |
| `range` | `9..36 V` | `min` and `max` |
| `tolerance` | `1 A ±10 %` | `nominal`, `minus`, and `plus` |
| `symmetric` | `±6 kV` | `±` and `max` |
| `at-least` | `≥ 1 kΩ` | `≥` and `min` |
| `at-most` | `≤ 5 A` | `≤` and `max` |
| `union` | `3.3 V or 5 V` | Each entry of `alternatives` |
| `typical` | `typ 5 V` | `typ` |

If you do not need columns, print `text`. It is always complete except for the conditions.

A width is one side of a tolerance. It has the fields `decimal` and `unit`, and the unit can be `%`. It has no `si`, because a width is a difference: a tolerance of 5 °C is 5 K, not 278.15 K. The exact ends of the range are in `min` and `max`.

For a union, `min` and `max` are the lowest and the highest end of all ranges. Each entry of `alternatives` has the fields `written`, `min`, `max`, `nominal`, `minus`, and `plus`.

This is the quantity `±6 kV`:

```json
{
  "state": "given",
  "text": "±6 kV",
  "unit": "kV",
  "written": "symmetric",
  "min": {"decimal": "-6", "rounded": false, "unit": "kV", "si": "-6000"},
  "max": {"decimal": "6", "rounded": false, "unit": "kV", "si": "6000"},
  "nominal": null,
  "minus": null,
  "plus": null,
  "typ": null,
  "alternatives": [],
  "conditions": []
}
```

## Status, conditions, sources, and notes

### Status

The status says how far a number is proven. It is one of `target`, `estimate`, `calculated`, `simulated`, `measured`, and `part-limit`.

A group or a table can set the status of everything in it. The document keeps the two origins apart in an object with two fields:

| Field | Type | Content |
|---|---|---|
| `own` | string or `null` | The status written on the element |
| `inherited` | string or `null` | The status from the group or table around it |

At most one of them is set. If an element has its own status, `inherited` is `null`. If both are `null`, the element has no status, which only happens where it states no quantity. The whole number in a cell of an `integer` column, such as a pin number, is not a quantity.

### Conditions

`conditions` has the same two fields, and each holds a list. The conditions that hold for an element are both lists together. A condition of the group that the element replaces with one of its own is not in `inherited`. The same is true if every number of the element has a condition with that name. If only some numbers have one, the group's condition is still in `inherited`: it holds for the other numbers, and a number's own condition goes before it.

A condition has these fields:

| Field | Type | Content |
|---|---|---|
| `text` | string | The whole condition, such as `T_amb = 25 °C` |
| `spans` | list | The same text in pieces, as in the section "Texts" |
| `kind` | string | `equals`, `in`, or `when` |
| `name` | string or `null` | The name, or what the state is about |
| `value` | quantity or `null` | The value for `equals`, or the range for `in` |
| `state` | string or `null` | The state for `when` |

The condition `when mode = charging` has the name `mode` and the state `charging`. In `when charging` the name is left out, so `name` is `null`.

A number can bring conditions of its own, as in `23 mΩ at T_amb = 25 °C`. They are in the field `conditions` of that number, not in the lists of the element.

### Sources

`sources` is a list. A source has these fields:

| Field | Type | Content |
|---|---|---|
| `kind` | string | `part`, `sim`, `report`, or `calc` |
| `name` | string | The part number, simulation, report, or calculation |
| `doc` | string or `null` | The document of a part |
| `at` | string or `null` | The place in the source |

Sources are not inherited. A source on a group belongs to the group.

### Notes

`notes` is a list of texts. Notes are not inherited either.

## Texts

Notes, text facts, and cells of a text column can contain code, subscripts, and references to other facts. Each of them arrives as an object with two fields:

| Field | Type | Content |
|---|---|---|
| `text` | string | The whole text without formatting |
| `spans` | list | The same text in pieces, in order |

Use `text` where you cannot format, such as in a search index. Otherwise, print the spans one after another. The field `kind` of a span says what it is:

| `kind` | Further fields | Print |
|---|---|---|
| `text` | `text` | The text as it is |
| `code` | `text` | The text in a monospaced font |
| `subscript` | `base`, `sub` | `base` with `sub` as its subscript |
| `reference` | `id`, `field`, `state`, `text`, `spans` | The spans in it |

A reference inserts what another fact says. The document has already looked it up, so `spans` holds the inserted content, and `text` holds the same without formatting. The spans can contain code, subscripts, and further references. If the other value is owed, `state` is `tbd` and the text is `tbd`. Otherwise `state` is `given`.

`id` and `field` name the origin, such as `abs.vbus` and `max`. You can use them to link to that fact. An inserted number brings its unit and the conditions written in it.

This is the note `below {abs.vbus.max}`:

```json
{
  "text": "below 22 V",
  "spans": [
    {"kind": "text", "text": "below "},
    {
      "kind": "reference",
      "id": "abs.vbus",
      "field": "max",
      "state": "given",
      "text": "22 V",
      "spans": [{"kind": "text", "text": "22 V"}]
    }
  ]
}
```

## Limits

References can insert at most 16 MiB of text in one document, and a reference can lead through at most 32 texts. Beyond either limit, there is no document but an error at the reference.
