# Evidence provenance

- `layout-column-chart.json` — one `visualContainer` from `Report/Layout` inside
  `Sales - L09 Start.pbix` (sha256 `361692b3…`), decoded from UTF-16LE and
  pretty printed. It is the column chart on the Overview page.
- `lesson-progression.txt` — visual inventory across the seven lesson files,
  produced by walking `Report/Layout` in each package.

Extraction (PowerShell):

```powershell
Copy-Item 'Sales - L09 Start.pbix' L09.zip
Expand-Archive L09.zip L09
[IO.File]::WriteAllText(
  'Layout.json',
  [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes('L09\Report\Layout'))
)
```

The npm packages cited in `docs/powerbi-evidence.md` §1 were unpacked from the
tarballs whose hashes are recorded there.
