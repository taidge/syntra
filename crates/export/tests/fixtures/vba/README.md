# Office VBA preservation fixtures

These are unchanged Apache POI test packages at commit
`87d103989142fe4e2e818df992dec738a5c97ab0`. The additional `.bin` extension
keeps the fixtures separate from files intended for interactive Office use.
See [LICENSE](LICENSE) and [NOTICE](NOTICE).

| Upstream package | Derived main types | Project |
| --- | --- | --- |
| [SimpleMacro.docm](https://github.com/apache/poi/blob/87d103989142fe4e2e818df992dec738a5c97ab0/test-data/document/SimpleMacro.docm) | DOTM | word/vbaProject.bin |
| [SimpleMacro.xlsm](https://github.com/apache/poi/blob/87d103989142fe4e2e818df992dec738a5c97ab0/test-data/spreadsheet/SimpleMacro.xlsm) | XLTM | xl/vbaProject.bin |
| [SimpleMacro.pptm](https://github.com/apache/poi/blob/87d103989142fe4e2e818df992dec738a5c97ab0/test-data/slideshow/SimpleMacro.pptm) | POTM, PPSM | ppt/vbaProject.bin |

Static review with oletools 0.60.2 found a single named procedure
`TestMacro` in each project. The source edits document content, a workbook
cell or slide text. No auto-execution procedure or external OPC relationship
was observed. Do not enable macros to run these tests.

The HTTP test creates the derived packages by changing only the main
content type. The independent reader in `tests/office/variant_evidence.py`
pins each upstream package digest, compares every uncompressed part,
resolves the project relationship, and checks the exact ZIP entry reported
when the upload uses an ordinary OOXML extension. The derived packages test
container recognition, not template instantiation or slideshow behavior.
