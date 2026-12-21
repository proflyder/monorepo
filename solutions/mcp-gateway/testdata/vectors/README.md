# Domain vectors (frozen)

Language-neutral vectors for the pure domain functions, read by the Rust runner
`crates/mcp-gateway/src/domain/vectors.rs`. There is no generator and no
`-update`.

```json
{
  "name": "resolve",
  "description": "why the vectors matter",
  "catalog": "optional catalog YAML for every case",
  "cases": [{"name": "exact_ru", "input": {"name": "планировщик"}, "expected": {"service": "scheduler"}}]
}
```

`expected` is the full result of a case. A behaviour change is a deliberate
vector edit with the reason in the PR, never a regeneration. Inputs are often
Russian on purpose: they are spoken service names (here «планировщик»,
"scheduler").

| File | Pins |
|---|---|
| `speech.json` | normalising a spoken string (Markdown, URLs, symbols, 160 rune limit) |
| `redact.json` | secret removal; the test builds `{{token}}`/`{{jwt}}`/`{{hex}}`/`{{telegram}}` values so long tokens never sit in the file |
| `resolve.json` | resolving a spoken name: case, ё/е, substring, one edit distance, errors |
| `catalog_errors.json` | every catalog validation rule and exact error text |
| `report_inputs.json` | inputs of the golden reports: catalog, loads, pods, checks, cluster workload list and Flux resources, clock in a fixed zone, giving `speech` and `details.text` |
