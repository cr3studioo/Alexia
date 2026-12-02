# Data desk

Ask questions about your data files and get charts.

- **Files:** `.csv`, `.tsv`, `.json`, `.parquet`, and `.xlsx` (only if DuckDB's `excel` extension is
  already on this computer; otherwise save the sheet as CSV). Only from folders you opened.
- **SQL only:** no Python and no model-written code runs. One read-only statement at a time, stopped
  after 20 seconds, on an in-memory database that cannot reach files or the network.
- **Nothing leaves the PC:** extensions are never downloaded and charts cannot load addresses.
  What a query returns is given to the model you use, like any tool result.
- Tables are forgotten when the plugin stops. Charts are kept in the plugin's own folder.
