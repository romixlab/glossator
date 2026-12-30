# glossator_facts

Fact files hold a product's facts (ratings, pinouts, limits) once, in KDL 2, for every document that states them. This library reads them into a model in which each element knows its file and byte span. Every error of every file is collected with its file, line and column.

A checked set of facts exports as one JSON document; its format is in [docs/export.md](docs/export.md). The editor changes one field of a file, or its layout, and keeps the comments.

It stands alone: it does not depend on the `glossator` crate. See the [repository README](../../README.md) and the area "Fact files" of [FEATURES.md](../../FEATURES.md).

```rust
let reading = glossator_facts::read_text(
    "spec/ratings.kdl",
    r#"
facts version=1 product="Lamp" rev="A"
group abs label="Absolute maximum ratings" {
    fact vin label="Input voltage" max="22 V" status=target
}
"#,
);
assert!(reading.problems.is_empty());
assert!(reading.set.get("abs.vin").is_some());
```
