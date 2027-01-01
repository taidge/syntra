"""Minimal hand-authored Strict documents, independent of the Transitional writer."""
from base64 import b64decode
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

BASE = 'http://purl.oclc.org/ooxml'
REL = BASE + '/officeDocument/relationships'
PKG = 'http://schemas.openxmlformats.org/package/2006'
MIME = 'application/vnd.openxmlformats-officedocument.'


def links(**targets):
    items = ''.join(f'<Relationship Id="{key}" Type="{REL}/{key}" Target="{target}"/>'
                    for key, target in targets.items())
    return f'<Relationships xmlns="{PKG}/relationships">{items}</Relationships>'


def write(stem, extension, main, parts):
    types = ('<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
             '<Default Extension="xml" ContentType="application/xml"/>')
    with ZipFile(Path(__file__).with_name(stem+'.'+extension), 'w') as package:
        def add(name, data):
            package.writestr(ZipInfo(name), data if isinstance(data, bytes) else data.encode(), compress_type=ZIP_DEFLATED)
        roots = dict(officeDocument=main)
        if stem == "strict":
            roots["extendedProperties"] = "metadata/properties.xml"
            extra = {
                "docx": "<Template>Letter.dotx</Template><Pages>9</Pages>",
                "xlsx": '<HeadingPairs><vt:vector size="2" baseType="variant">'
                        '<vt:variant><vt:lpstr>Worksheets</vt:lpstr></vt:variant>'
                        '<vt:variant><vt:i4>1</vt:i4></vt:variant></vt:vector></HeadingPairs>'
                        '<TitlesOfParts><vt:vector size="1" baseType="lpstr"><vt:lpstr>Data</vt:lpstr></vt:vector></TitlesOfParts>',
                "pptx": "<PresentationFormat>Custom</PresentationFormat><Slides>1</Slides><Notes>0</Notes>",
            }
            parts[roots["extendedProperties"]] = ("extended-properties", f"""
<ep:Properties xmlns:ep="{BASE}/officeDocument/extendedProperties"
 xmlns="{BASE}/officeDocument/extendedProperties" xmlns:vt="{BASE}/officeDocument/docPropsVTypes">
  <ep:Manager>林 &amp; Lee</ep:Manager><Company> A &lt; B </Company>
  {extra[extension]}<HyperlinkBase>https://example.invalid/a/</HyperlinkBase>
  <Application>Fixture</Application><AppVersion>16.0000</AppVersion>
</ep:Properties>""")
        add('_rels/.rels', links(**roots))
        for name, (kind, data) in parts.items():
            if name.endswith('.png'):
                types += '<Default Extension="png" ContentType="image/png"/>'
            elif kind:
                types += f'<Override PartName="/{name}" ContentType="{MIME}{kind}+xml"/>'
            add(name, data)
        add('[Content_Types].xml', f'<Types xmlns="{PKG}/content-types">{types}</Types>')


def logical_indents():
    # Fixed distances intentionally disagree with character distances.
    rows = [
        ("BaseL", False, "start", ''),
        ("BaseR", True, "start", ''),
        ("LeadL", False, "start", 'w:start="1080" w:startChars="250" w:end="240"'),
        ("LeadR", True, "start", 'w:start="1080" w:startChars="250" w:end="240"'),
        ("TailR", True, "end", 'w:start="360" w:end="1440" w:endChars="125"'),
        ("TailL", False, "end", 'w:start="360" w:end="1440" w:endChars="125"'),
        ("Zero", True, "start", 'w:start="900" w:startChars="0" w:endChars="-50"'),
        ("First", True, "start", 'w:startChars="300" w:endChars="100" w:hangingChars="75"'),
    ]
    body = ''.join(
        f'<w:p><w:pPr><w:bidi w:val="{str(rtl).lower()}"/><w:ind {attrs}/>'
        f'<w:jc w:val="{align}"/></w:pPr><w:r><w:t>{label}</w:t></w:r></w:p>'
        for label, rtl, align, attrs in rows)
    write('strict-logical', 'docx', 'word/document.xml', {
        'word/document.xml': ('wordprocessingml.document.main', f'''
<w:document xmlns:w="{BASE}/wordprocessingml/main" w:conformance="strict">
  <w:body>{body}</w:body>
</w:document>''')})


def generate():
    logical_indents()
    for units in (False, True):
        generate_variant(units)


def generate_variant(units):
    stem = 'strict-units' if units else 'strict'
    body = '''  <w:body>
    <w:p><w:pPr>
      <w:tabs><w:tab w:val="center" w:pos="2in"/></w:tabs>
      <w:spacing w:before="0.5pc" w:after="1pi" w:line="18pt" w:lineRule="exact"/>
      <w:ind w:start="1.27cm" w:end="-6pt" w:hanging="0.25in"/>
    </w:pPr><w:r><w:rPr><w:b/><w:sz w:val="10.5pt"/></w:rPr><w:t>Strict 原文</w:t></w:r></w:p>
    <w:sectPr><w:pgSz w:w="180mm" w:h="24.5cm"/>
      <w:pgMar w:top="-0.75in" w:right="5pc" w:bottom="12.7mm" w:left="54pt"
               w:header="2pi" w:footer="0.635cm" w:gutter="0"/>
    </w:sectPr>
  </w:body>''' if units else (
        '  <w:body><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Strict 原文</w:t></w:r></w:p></w:body>')
    write(stem, 'docx', 'word/document.xml', {
        'word/document.xml': ('wordprocessingml.document.main', f'''
<w:document xmlns:w="{BASE}/wordprocessingml/main" w:conformance="strict">
{body}
</w:document>''')})
    sheet = BASE+'/spreadsheetml/main'
    rel_namespace = f' xmlns:r="{REL}"' if units else ''
    drawing_ref = '<drawing r:id="drawing"/>' if units else ''
    drawing = {
        'xl/worksheets/_rels/sheet1.xml.rels': (None, links(drawing='../drawings/drawing1.xml')),
        'xl/drawings/_rels/drawing1.xml.rels': (None, links(image='../media/pixel.png')),
        'xl/media/pixel.png': (None, b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==')),
        'xl/drawings/drawing1.xml': ('drawing', f'''
<xdr:wsDr xmlns:xdr="{BASE}/drawingml/spreadsheetDrawing" xmlns:a="{BASE}/drawingml/main" xmlns:r="{REL}">
  <xdr:oneCellAnchor>
    <xdr:from><xdr:col>2</xdr:col><xdr:colOff>0.25in</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>6pt</xdr:rowOff></xdr:from>
    <xdr:ext cx="457200" cy="304800"/>
    <xdr:pic>
      <xdr:nvPicPr><xdr:cNvPr id="1" name="Sample"/><xdr:cNvPicPr/></xdr:nvPicPr>
      <xdr:blipFill><a:blip r:embed="image"/><a:srcRect l="12.5%" t="5%"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>
      <xdr:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr>
    </xdr:pic>
    <xdr:clientData/>
  </xdr:oneCellAnchor>
</xdr:wsDr>''')
    } if units else {}
    write(stem, 'xlsx', 'xl/workbook.xml', {
        'xl/workbook.xml': ('spreadsheetml.sheet.main', f'''
<workbook xmlns="{sheet}" xmlns:r="{REL}" conformance="strict">
  <sheets><sheet name="Data" sheetId="1" r:id="worksheet"/></sheets>
</workbook>'''),
        'xl/_rels/workbook.xml.rels': (None, links(worksheet='worksheets/sheet1.xml')),
        'xl/worksheets/sheet1.xml': ('spreadsheetml.worksheet', f'''
<worksheet xmlns="{sheet}"{rel_namespace}><sheetData><row r="1">
  <c r="A1"><v>7</v></c><c r="B1"><f>A1*3</f><v>21</v></c>
</row></sheetData>{drawing_ref}</worksheet>'''),
        **drawing})
    namespaces = f'xmlns:p="{BASE}/presentationml/main" xmlns:a="{BASE}/drawingml/main" xmlns:r="{REL}"'
    tree = ('<p:nvGrpSpPr><p:cNvPr id="1" name="Root"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
            '<p:grpSpPr/>')
    colors = ''.join(f'<a:{key}><a:srgbClr val="{rgb}"/></a:{key}>'
                     for key, rgb in zip('dk1 lt1 dk2 lt2 accent1 accent2 accent3 accent4 accent5 accent6 hlink folHlink'.split(),
                                         '000000 FFFFFF 122333 EEEEEE 214366 882211 225533 552288 137977 A88515 225599 889911'.split()))
    fonts = '<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>'
    fill = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    offset = 'x="75pt" y="3.125pi"' if units else 'x="952500" y="476250"'
    insets = ' lIns="0.25in" rIns="1pc" tIns="1.5pt" bIns="0.127cm"' if units else ''
    spacing = '<a:pPr><a:lnSpc><a:spcPct val="125%"/></a:lnSpc></a:pPr>' if units else ''
    write(stem, 'pptx', 'ppt/presentation.xml', {
        'ppt/presentation.xml': ('presentationml.presentation.main', f'''
<p:presentation {namespaces} conformance="strict">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="slideMaster"/></p:sldMasterIdLst>
  <p:sldIdLst><p:sldId id="256" r:id="slide"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>'''),
        'ppt/_rels/presentation.xml.rels': (None, links(slide='slides/slide1.xml', slideMaster='slideMasters/master.xml')),
        'ppt/slides/_rels/slide1.xml.rels': (None, links(slideLayout='../slideLayouts/layout.xml')),
        'ppt/slideMasters/_rels/master.xml.rels': (None, links(slideLayout='../slideLayouts/layout.xml', theme='../theme/theme.xml')),
        'ppt/slideLayouts/_rels/layout.xml.rels': (None, links(slideMaster='../slideMasters/master.xml')),
        'ppt/slideLayouts/layout.xml': ('presentationml.slideLayout', f"""
<p:sldLayout {namespaces} type="blank"><p:cSld><p:spTree>{tree}</p:spTree></p:cSld></p:sldLayout>"""),
        'ppt/slideMasters/master.xml': ('presentationml.slideMaster', f"""
<p:sldMaster {namespaces}><p:cSld><p:spTree>{tree}</p:spTree></p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2"
   accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="slideLayout"/></p:sldLayoutIdLst>
</p:sldMaster>"""),
        'ppt/theme/theme.xml': ('theme', f"""
<a:theme {namespaces} name="Basic"><a:themeElements><a:clrScheme name="Colors">{colors}</a:clrScheme>
  <a:fontScheme name="Fonts"><a:majorFont>{fonts}</a:majorFont><a:minorFont>{fonts}</a:minorFont></a:fontScheme>
  <a:fmtScheme name="Styles"><a:fillStyleLst>{fill*3}</a:fillStyleLst>
    <a:lnStyleLst>{('<a:ln>'+fill+'</a:ln>')*3}</a:lnStyleLst>
    <a:effectStyleLst>{'<a:effectStyle><a:effectLst/></a:effectStyle>'*3}</a:effectStyleLst>
    <a:bgFillStyleLst>{fill*3}</a:bgFillStyleLst>
  </a:fmtScheme></a:themeElements></a:theme>"""),
        'ppt/slides/slide1.xml': ('presentationml.slide', f'''
<p:sld {namespaces}><p:cSld><p:spTree>{tree}
<p:sp><p:nvSpPr><p:cNvPr id="2" name="Text"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
  <p:spPr><a:xfrm><a:off {offset}/><a:ext cx="3810000" cy="952500"/></a:xfrm>
  <a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
  <p:txBody><a:bodyPr{insets}/><a:p>{spacing}<a:r><a:rPr b="1"/><a:t>Strict 原文</a:t></a:r></a:p></p:txBody>
</p:sp></p:spTree></p:cSld></p:sld>''')})


if __name__ == '__main__':
    generate()
