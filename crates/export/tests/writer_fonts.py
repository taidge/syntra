"""D01. Mixed script font resolution with independent OOXML input and oracle."""
from io import BytesIO
from pathlib import Path
import re
from zipfile import ZipFile, ZipInfo

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
MIME = "application/vnd.openxmlformats-officedocument."
PKG = "http://schemas.openxmlformats.org/package/2006/"


LATIN, HIGH, MONO, CJK = "Arial", "Times New Roman", "Courier New", "SimSun"
FACES = {LATIN:("arial","liberationsans"), HIGH:("timesnewroman","liberationserif"),
         MONO:("couriernew","liberationmono"), CJK:("simsun","notosanscjk","notoserifcjk","droidsansfallback","microsoftyahei")}


def typeface(name):
    # Match the PostScript family after stripping style and subset markers.
    # In particular Arial Narrow is a different family from Arial.
    name = name.split("+")[-1].replace(" ","").lower()
    name = re.sub(r"-?(?:bolditalic|boldoblique|regular|bold|italic|oblique)?(?:mt)?$", "", name)
    name = re.sub(r"(notos(?:ans|erif)cjk)(?:jp|kr|tc|sc|hk)$", r"\1", name)
    return name.removesuffix("ps")


def source():
    with ZipFile(Path(__file__).parent/"fixtures/render-audit.docx") as package:
        theme = package.read("word/theme/theme1.xml").decode()
    for group, family in [("majorFont","Times New Roman"), ("minorFont","Arial")]:
        theme, n = re.subn('(<a:'+group+r'>\s*<a:latin typeface=")[^"]+', r'\g<1>'+family, theme)
        assert n == 1
    theme = re.sub('(<a:font script="Hans" typeface=")[^"]+', r'\g<1>SimSun', theme)
    theme = re.sub('(<a:font script="Hebr" typeface=")[^"]+', r'\g<1>Arial', theme)
    styles = f"""<w:styles xmlns:w="{W}">
<w:docDefaults><w:rPrDefault><w:rPr>
<w:rFonts w:asciiTheme="minorAscii" w:hAnsiTheme="majorHAnsi" w:eastAsiaTheme="minorEastAsia" w:cstheme="minorBidi"/>
<w:sz w:val="24"/><w:szCs w:val="32"/><w:lang w:val="en-US" w:eastAsia="zh-CN" w:bidi="he-IL"/>
</w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Base"><w:name w:val="Base"/><w:basedOn w:val="Normal"/><w:pPr><w:bidi/></w:pPr>
<w:rPr><w:rFonts w:ascii="Courier New"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Child"><w:name w:val="Child"/><w:basedOn w:val="Base"/>
<w:rPr><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Accent"><w:name w:val="Accent"/>
<w:rPr><w:rFonts w:hAnsi="Arial"/><w:i/></w:rPr></w:style>
</w:styles>"""
    document = f"""<w:document xmlns:w="{W}"><w:body>
<w:p><w:r><w:t>LatinΩe</w:t></w:r><w:r><w:t>́中文</w:t></w:r>
<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:hint="eastAsia"/><w:lang w:eastAsia="ja-JP"/></w:rPr><w:t>āǎɑ</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Child"/><w:ind w:start="720" w:end="240" w:firstLine="360"/><w:jc w:val="start"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Accent"/></w:rPr><w:t>BaseÉ</w:t></w:r></w:p>
<w:p><w:pPr><w:bidi/><w:ind w:left="720" w:right="240"/><w:jc w:val="end"/></w:pPr><w:r><w:rPr><w:bCs/><w:rtl/></w:rPr><w:t>שלום</w:t></w:r></w:p>
<w:p><w:r><w:rPr><w:rFonts w:cs="Courier New"/><w:iCs/><w:szCs w:val="36"/><w:cs/></w:rPr><w:t>CS42</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Child"/><w:bidi w:val="0"/><w:ind w:left="720" w:right="240" w:firstLine="360"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Times New Roman"/><w:b/></w:rPr><w:t>Direct</w:t></w:r></w:p>
<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"""
    parts = {
        "word/document.xml": ("wordprocessingml.document.main",document),
        "word/styles.xml": ("wordprocessingml.styles",styles),
        "word/fontTable.xml": ("wordprocessingml.fontTable",f'<w:fonts xmlns:w="{W}"><w:font w:name="SimSun"><w:charset w:val="86"/></w:font></w:fonts>'),
        "word/settings.xml": ("wordprocessingml.settings",f'<w:settings xmlns:w="{W}"><w:themeFontLang w:val="en-US" w:eastAsia="zh-CN" w:bidi="he-IL"/></w:settings>'),
        "word/theme/theme1.xml": ("theme",theme),
    }
    overrides = "".join(f'<Override PartName="/{name}" ContentType="{MIME}{kind}+xml"/>' for name,(kind,_) in parts.items())
    files = {name:content for name,(_,content) in parts.items()}
    files["[Content_Types].xml"] = (f'<Types xmlns="{PKG}content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{overrides}</Types>')
    def rels(**paths):
        return (f'<Relationships xmlns="{PKG}relationships">' + "".join(
            f'<Relationship Id="{key}" Type="{REL}{key}" Target="{path}"/>' for key,path in paths.items()) + '</Relationships>')
    files["_rels/.rels"] = rels(officeDocument="word/document.xml")
    files["word/_rels/document.xml.rels"] = rels(styles="styles.xml",fontTable="fontTable.xml",settings="settings.xml",theme="theme/theme1.xml")
    data = BytesIO()
    with ZipFile(data,"w") as package:
        for name,content in files.items():
            info = ZipInfo(name)
            info.create_system = 0
            package.writestr(info,content)
    return data.getvalue()


def restyle(download):
    """Change style and font declarations without touching the downloaded story."""
    from xml.etree import ElementTree as ET
    data = BytesIO()
    w = "{"+W+"}"
    a = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
    with ZipFile(BytesIO(download)) as src, ZipFile(data, "w") as dst:
        for name in src.namelist():
            raw = src.read(name)
            if name == "word/theme/theme1.xml":
                theme = ET.fromstring(raw)
                for slot, value in [("minor","Times New Roman"),("major","Courier New")]:
                    theme.find(".//"+a+slot+"Font/"+a+"latin").set("typeface",value)
                raw = ET.tostring(theme, encoding="utf-8")
            elif name == "word/fontTable.xml":
                table = ET.fromstring(raw)
                table.find(w+"font[@"+w+"name='SimSun']/"+w+"charset").set(w+"val","00")
                raw = ET.tostring(table,encoding="utf-8")
            elif name == "word/styles.xml":
                root = ET.fromstring(raw)
                styles = {s.get(w+"styleId"):s.find(w+"rPr") for s in root.findall(w+"style")}
                root.find(".//"+w+"style[@"+w+"styleId='Base']/"+w+"pPr/"+w+"bidi").set(w+"val","0")
                styles["Base"].find(w+"rFonts").set(w+"ascii","Arial")
                styles["Child"].find(w+"sz").set(w+"val","30")
                marker = styles["Accent"].find(w+"i")
                styles["Accent"].remove(marker)
                raw = ET.tostring(root,encoding="utf-8")
            info = ZipInfo(name)
            info.create_system = 0
            dst.writestr(info,raw)
    return data.getvalue()
