# Application starters

Each folder in `starters/` is a generator input, not a runnable project. A
folder holds the sources of one starter and no manifest, so it does not
install or run as checked out. The generator copies the sources, renders the
manifest and the project README with the pinned version, installs the public
package and runs the starter's smoke test in a new directory outside the
checkout.

## 1. Channels

A channel is one starter kind. Each channel has one folder, `starters/<channel>/`.

- `typescript-node`: a Node.js app with no UI, on the npm package.
- `python-console`: a Python console app, on the PyPI package.
- `swift-package`: a Swift package, on the SwiftPM package (macOS only).
- `react-vite`: a React and Vite web app, on the React adapter and the npm package.

The verified package versions and hosts of each starter are in the
[integration guide](../docs/content/integration/index.md).

C# and Rust have no starter yet. They are tracked in
[#1037](https://github.com/thekaveh/VMx/issues/1037) and
[#1038](https://github.com/thekaveh/VMx/issues/1038).

Every channel generates the same notes application: `ComponentVMOf` leaves in a
`CompositeVM` with one save command. To choose another view-model family, see
[Choosing A Type](../docs/content/primitives/viewmodel-families/choosing-a-type.md).

## 2. Generate a starter

Run this command from the root of a VMx checkout:

```sh
python3 tools/create-starter.py --channel <channel>
```

Without `--target`, the generator writes the starter to a new temporary
directory. Without `--version`, it pins the latest public release of the
channel's package. Run `python3 tools/create-starter.py --help` for the other
options.

## 3. Rules for this folder

- Do not build or run a starter inside `starters/`. A stray file, such as
  `node_modules`, fails the allowlist in `tools/create-starter.py`. List the
  ignored files with `git clean -ndX starters/`, then remove them with
  `git clean -fdX starters/`.
- Do not add a `README.md` or a manifest to a channel folder. The allowlist
  rejects every file that it does not name.
- Run the `python-console` channel with an interpreter outside the checkout,
  not `langs/python/.venv`. See [`tools/README.md`](../tools/README.md).
