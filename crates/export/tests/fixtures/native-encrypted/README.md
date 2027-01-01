# Microsoft Office encrypted examples

The Word and Excel files are unchanged public test fixtures from
[msoffcrypto-tool](https://github.com/nolze/msoffcrypto-tool/tree/3c0e8abe2ae32034a4e326e7f7059dad66a4994e/tests/inputs),
distributed under the [MIT license](LICENSE.txt). The upstream
[comparison test](https://github.com/nolze/msoffcrypto-tool/blob/3c0e8abe2ae32034a4e326e7f7059dad66a4994e/tests/test_compare_known_output.py)
provides the fixture password and maps each input to its
[plaintext counterpart](https://github.com/nolze/msoffcrypto-tool/tree/3c0e8abe2ae32034a4e326e7f7059dad66a4994e/tests/outputs).
The application and version below come from the corresponding plaintext
`docProps/app.xml`. This is metadata evidence, not a local Microsoft Office run.

| Encrypted input | Companion | Application | Version | Expected content |
| --- | --- | --- | --- | --- |
| example_password.docx | example.docx | Microsoft Office Word | 16.0000 | Two paragraphs, “Lorem ipsum” followed by an empty paragraph |
| example_password.xlsx | example.xlsx | Microsoft Macintosh Excel | 16.0300 | A1 “lorem” and B1 “ipsum” on the first sheet |

The PowerPoint sample `testPPT_protected_passtika.pptx` is an unchanged
[Apache Tika test document](https://github.com/apache/tika/blob/547ce4af36acac6006c4112351d575ead0a45595/tika-parsers/tika-parsers-standard/tika-parsers-standard-modules/tika-parser-microsoft-module/src/test/resources/test-documents/testPPT_protected_passtika.pptx).
See [TIKA-LICENSE.txt](TIKA-LICENSE.txt) and [TIKA-NOTICE.txt](TIKA-NOTICE.txt).
The [upstream test](https://github.com/apache/tika/blob/547ce4af36acac6006c4112351d575ead0a45595/tika-parsers/tika-parsers-standard/tika-parsers-standard-modules/tika-parser-microsoft-module/src/test/java/org/apache/tika/parser/microsoft/ooxml/OOXMLParserTest.java)
provides the public test password and expected slide text. LibreOffice
reports the generator as Microsoft Office PowerPoint and opens one slide
titled “Encrypted”.

The reader pins the encrypted SHA-256 values in `e2e/tests/office_variants.py`
and opens these copies read-only with macros and link updates disabled.
The server receives only the encrypted bytes. Both the original extension
and the other application's extension must preserve every byte on download.
