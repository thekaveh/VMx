# Assets

Images used by the repository README, the docs opener and the C# package README.

| File                                                           | Used by                                                                                          | How it is made                                                    |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------- |
| `architecture.html`, `architecture.svg`, `architecture.png`    | `README.md` shows the SVG                                                                        | `tools/generate-doc-diagrams.py` writes all three from one source |
| `class-diagram.html`, `class-diagram.svg`, `class-diagram.png` | `README.md` shows the SVG                                                                        | `tools/generate-doc-diagrams.py` writes all three from one source |
| `vmx-poster.png` (1600 x 900)                                  | `docs/opener.yaml`, `README.md`, `docs/content/index.md`, `langs/csharp/packaging/VMx/README.md` | no generator in this repository                                   |
| `vmx-github-social-preview.png` (1280 x 640)                   | nothing in this repository                                                                       | no generator in this repository                                   |

GitHub does not use `vmx-github-social-preview.png` today, because the repository
has no uploaded social preview. To use it, upload it in the repository settings,
under General, Social preview. Upload it again after each change to the file.
