# Roadmap

Works today: reading an assembly, importing its bill of materials, assigning articles, comparing, costs and
stock, documents, a window in the browser and the command line.

## Next

- **STEP, DXF, GLB and the design itself in NABS**, as soon as it accepts these files
  ([requirement 1](docs/requirements.md)). Then also an interactive 3D view beside the article.
- **Ready-made programs** for Windows, macOS and Linux, so nobody has to install Rust.
- **Material, weight and finish of parts** in NABS, as soon as the import has fields for them.
- **Manufacturing costs in the comparison**, as soon as NABS offers a calculation for a structure that is not saved.

## Later

- **A panel inside SolidCraft.** Its plugins cannot reach a network today. When they can, or when a plugin may
  talk to a program on the same computer, the same functions move into a panel.
- **The open design instead of the saved one**, through the MCP server SolidCraft brings along. It is a second
  way to read, for people who use it; the connector keeps working without it and without any AI.
- **Assistants.** SolidCraft and NABS both offer MCP servers. "Which bracket of ours fits here?" needs both and
  no code here. Changes stay proposals that a person confirms.
- **Other CAD systems.** The mapping and everything after it know no SolidCraft. The next reader decides what
  the shared part looks like.
- **Virtual factory.** The example conveyor in the [virtual factory](https://github.com/notbs-org/virtual-factory).
