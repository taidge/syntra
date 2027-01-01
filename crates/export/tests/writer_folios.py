"""D02. Numbered headers, inherited parts and intentional parity pages."""
from io import BytesIO
from xml.sax.saxutils import escape, quoteattr
from zipfile import ZipFile, ZipInfo
from xml.etree import ElementTree as ET

import pymupdf
from writer_fonts import FACES, LATIN, HIGH, MONO, CJK, typeface
from make_writer_citations import W, R, PKG, TYPE


REGIONAL = {"folio-regional", "folio-fallback"}
CONDITIONAL = {"folio-conditional", "folio-arithmetic", "folio-decimals", *REGIONAL}


def source(case="folios", *, restart=False, arabic=True, following="nextPage", omit_first=False):
    assert case in ("folios","folio-breaks","folio-body","folio-flow","folio-break-flow","folio-tables") or case in FIELD_CASES
    pictures = case == "folio-pictures"
    conditional = case in CONDITIONAL
    files = {}
    types = ['<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>',
             f'<Override PartName="/word/document.xml" ContentType="{TYPE}document.main+xml"/>']
    links = []

    def part(key, kind, xml):
        path = key + ".xml"
        files["word/"+path] = xml
        types.append(f'<Override PartName="/word/{path}" ContentType="{TYPE}{kind}+xml"/>')
        links.append(f'<Relationship Id="{key}" Type="{R}/{kind}" Target="{path}"/>')

    def running(key, kind, align, field):
        tag = "hdr" if kind == "header" else "ftr"
        code = {"simple": '<w:fldSimple w:instr=" PAGE "><w:r><w:t>998</w:t></w:r></w:fldSimple>',
                "complex": ('<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PA</w:instrText></w:r>'
                            '<w:r><w:instrText>GE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>'
                            '<w:r><w:t>999</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>'),
                None: ""}[field]
        part(key,kind,f'<w:{tag} xmlns:w="{W}"><w:p><w:pPr><w:jc w:val="{align}"/></w:pPr>'
                      f'<w:r><w:t>{key}</w:t></w:r>{code}</w:p></w:{tag}>')

    def section(kind, refs, size, start=None, title=False, fmt=None):
        width,height = size
        parts = "".join(f'<w:{k}Reference w:type="{scope}" r:id="{key}"/>' for k,scope,key in refs)
        orient = ' w:orient="landscape"' if width > height else ''
        style = f' w:fmt="{fmt}"' if fmt else ""
        if start is not None:
            style += f' w:start="{start}"'
        number = f'<w:pgNumType{style}/>' if style else ""
        return (f'<w:sectPr>{parts}<w:type w:val="{kind}"/>'
                f'<w:pgSz w:w="{20*width}" w:h="{20*height}"{orient}/>'
                '<w:pgMar w:top="1200" w:bottom="1200" w:left="840" w:right="840" w:header="400" w:footer="400"/>'
                f'{number}'+('<w:titlePg/>' if title else '')+'</w:sectPr>')

    def line(text, end="", new=False):
        prefix = '<w:r><w:br w:type="page"/></w:r>' if new else ''
        return f'<w:p><w:pPr>{end}</w:pPr>{prefix}<w:r><w:t>{text}</w:t></w:r></w:p>'

    def literal(t):
        return f'<w:r><w:t>{t}</w:t></w:r>'

    def field(code, simple=False):
        if simple:
            return f'<w:fldSimple w:instr={quoteattr(code)}>{literal("997")}</w:fldSimple>'
        cut = code.index("of")+1 if pictures and "of" in code else 2
        return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
                f'<w:r><w:instrText>{code[:cut]}</w:instrText></w:r>'
                f'<w:r><w:instrText>{code[cut:]}</w:instrText></w:r>'
                '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + literal("996") +
                '<w:r><w:fldChar w:fldCharType="end"/></w:r>')

    def complex_field(mark, *pieces):
        def part(item):
            if item.startswith('<w:r>'):
                return item
            return f'<w:r><w:instrText xml:space="preserve">{escape(item)}</w:instrText></w:r>'
        return ('<w:r><w:fldChar w:fldCharType="begin"/></w:r>' + ''.join(map(part, pieces)) +
                '<w:r><w:fldChar w:fldCharType="separate"/></w:r>' + literal(mark) +
                '<w:r><w:fldChar w:fldCharType="end"/></w:r>')

    if case in ("folio-flow","folio-tables"):
        running("Top","header","center","simple")
        running("Bottom","footer","center","complex")
        refs = [("header","default","Top"),("footer","default","Bottom")]

        def para(runs):
            return ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                    '</w:pPr>' + runs + '</w:p>')

        def row(i):
            label = "Heading" if not i else f"Key{i:02}"
            props = '' if i else '<w:trPr><w:tblHeader/></w:trPr>'
            merge = '<w:vMerge w:val="restart"/>' if i == 7 else '<w:vMerge/>' if i in (8,9) else ''
            key = "<w:p/>" if i in (8,9) else para(literal(label))
            value = literal("Number") if not i else literal(f"Line{i:02}=") + field("PAGE",True)
            if i == 19:
                value += literal(" long" * 216) + field("PAGE")
            return (f'<w:tr>{props}<w:tc><w:tcPr>{merge}</w:tcPr>{key}</w:tc>'
                    f'<w:tc>{para(value)}</w:tc></w:tr>')

        def grid(prefix, width, size, nested):
            rows = []
            for i in range(size):
                props = '<w:trPr><w:tblHeader/></w:trPr>' if i < 2 else ''
                merge = '<w:vMerge w:val="restart"/>' if i == 0 else '<w:vMerge/>' if i < 3 else ''
                name = f"{prefix}{i:02}"
                key = "<w:p/>" if i in (1,2) else para(literal(name))
                value = literal(prefix + "Head" + str(i)) if i < 2 else literal(name + "=") + field("PAGE",True)
                cells = (f'<w:tc><w:tcPr>{merge}</w:tcPr>{key}</w:tc><w:tc>{para(value)}</w:tc>')
                if i in nested:
                    cells = nested[i]
                rows.append(f'<w:tr>{props}{cells}</w:tr>')
            return ('<w:tbl><w:tblPr/><w:tblGrid>' + f'<w:gridCol w:w="{width}"/>'*2 +
                    '</w:tblGrid>' + ''.join(rows) + '</w:tbl>')

        if case == "folio-tables":
            deep = grid("C",1450,24,{})
            left = grid("A",1700,33,{9:'<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>' +
                                    para(literal("StartC")) + deep + para(literal("EndC")) + '</w:tc>'})
            right = grid("B",1700,20,{})
            pair = ''.join('<w:tc>' + para(literal("Start"+key)) + table +
                           para(literal("End"+key)) + '</w:tc>' for key,table in [("A",left),("B",right)])
            body = (grid("X",3900,12,{4:pair}) + para(literal("Total=")+field("NUMPAGES")) +
                    section("nextPage",refs,(480,360)))
        else:
            words = " ".join(f"W{i:03}" for i in range(320))
            body = (para(literal(words) + field("PAGE") + literal("/") + field("NUMPAGES",True)) +
                    '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2100"/><w:gridCol w:w="3400"/></w:tblGrid>' +
                    "".join(map(row, range(32))) + '</w:tbl>' + line("Closing") + section("nextPage",refs,(360,360)))
    elif case in ("folio-breaks","folio-break-flow"):
        running("Title","header","center","simple")
        running("Intro","footer","center",None)
        refs = [("header","default","Title"),("footer","default","Intro")]
        first = section("nextPage",refs,(360,432),1)
        last = section("nextPage",[],(360,432),11)
        def tracked(tag, author, number):
            return (f'<w:{tag} w:author="{author}" w:id="{number}" w:date="2026-02-03T08:00:00+00:00">'
                    f'<w:r><w:br w:type="page"/></w:r></w:{tag}>')
        body = (f'<w:p><w:pPr>{first}</w:pPr><w:r><w:t>North</w:t></w:r>' + tracked("ins","Ada",1) +
                '<w:r><w:t>Mid</w:t></w:r>' + tracked("del","Ben",2) + '<w:r><w:t>South</w:t></w:r></w:p>'
                + line("Closing") + last)
        if case == "folio-break-flow":
            def chunk(prefix):
                return literal(" ".join(f"{prefix}{i:03}" for i in range(224)))
            body = ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="360" w:lineRule="exact"/>'
                    '</w:pPr>' + chunk("N") + tracked("ins","Ada",1) + chunk("M") +
                    tracked("ins","Ben",2) + chunk("S") + '</w:p>' + first)
    elif case == "folio-crossrefs":
        part("numbering","numbering", f'<w:numbering xmlns:w="{W}">'
             '<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>'
             '<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
             '<w:lvlText w:val="Part %1."/></w:lvl>'
             '<w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/>'
             '<w:lvlText w:val="%2)"/></w:lvl></w:abstractNum>'
             '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>')
        def item(level, runs):
            return (f'<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/>'
                    '</w:numPr></w:pPr>' + runs + '</w:p>')
        br = '<w:r><w:br w:type="page"/></w:r>'
        body = (item(0, literal("Intro")) +
                "<w:p>" + br + literal("Forward=") + field(r"REF Tip \r \p",True) + "</w:p>"
                "<w:p>" + literal("Local=") + field(r"REF Tip \p \n") + "</w:p>" +
                item(0, literal("Main")) +
                item(1, '<w:bookmarkStart w:id="1" w:name="Tip"/>' + literal("Leaf") +
                     '<w:bookmarkEnd w:id="1"/>') +
                "<w:p>" + literal("Near=") + field(r"REF Tip \r \p") + "</w:p>"
                "<w:p>" + br + literal("Full=") + field(r"REF Tip \w \p",True) + "</w:p>"
                "<w:p>" + literal("Trim=") + field(r"REF Tip \t \w") + "</w:p>"
                "<w:p>" + literal("Title=") + field("REF Tip",True) + "</w:p>" +
                line("Fourth") + section("nextPage", [], (360,432)))
    elif case == "folio-ranges":
        br = '<w:r><w:br w:type="page"/></w:r>'
        cells = [["90","80","70"],["2","3","=SUM(LEFT)"],["4","5","=PRODUCT(LEFT)"],
                 ["=SUM(ABOVE)","=AVERAGE(ABOVE)","=SUM(A2:B3)"]]
        table = '<w:tbl><w:tblPr/><w:tblGrid>' + '<w:gridCol w:w="1600"/>'*3 + '</w:tblGrid>'
        for i,row in enumerate(cells):
            table += '<w:tr>' + ('<w:trPr><w:tblHeader/></w:trPr>' if i==0 else '')
            for j,value in enumerate(row):
                table += '<w:tc><w:tcPr><w:tcW w:w="1600" w:type="dxa"/></w:tcPr><w:p>'
                if (i,j)==(0,0):
                    table += '<w:bookmarkStart w:id="7" w:name="Fees"/>'
                table += field(value, (i+j)%2==0) if value.startswith("=") else literal(value)
                if (i,j)==(3,2):
                    table += '<w:bookmarkEnd w:id="7"/>'
                table += '</w:p></w:tc>'
            table += '</w:tr>'
        table += '</w:tbl>'
        body = (line("Intro") + "<w:p>" + br + literal("Before=") + field(r"REF Fees \p", True) +
                "</w:p>" + table + "<w:p>" + br + literal("After=") + field(r"REF Fees \p") +
                "</w:p><w:p>" + literal("Total=") + field("=SUM(Fees R2C1:R3C2)", True) +
                "</w:p><w:p>" + literal("First=") + field("=Fees A2*2") +
                "</w:p><w:p>" + literal("Row=") + field("=SUM(Fees R2)", True) +
                "</w:p><w:p>" + literal("Column=") + field("=SUM(Fees C2)") +
                "</w:p><w:p>" + literal("Cell=") + field("=SUM(Fees C2:C2)", True) + "</w:p>" +
                line("Fourth") + section("nextPage", [], (360,432)))
    elif case == "folio-references":
        header = complex_field("991", 'IF TotalPages > 2 "Long" "Short"')
        footer = complex_field("992", 'IF "', field("REF Fruit"), '" = "Or*" "Citrus" "Other"')
        refs = []
        for name, kind, tag, text in (("Head","header","hdr",header),("Foot","footer","ftr",footer)):
            middle = '<w:p><w:pPr><w:jc w:val="center"/></w:pPr>' + text + '</w:p>'
            part(name,kind,f'<w:{tag} xmlns:w="{W}">{middle}</w:{tag}>')
            refs.append((kind,"default",name))
        br = '<w:r><w:br w:type="page"/></w:r>'
        cell = complex_field("993", "IF ",field("=A1*2"),' = 24 "Double" "Changed"')
        body = (line("Intro") + "<w:p>" + br + literal("Forward=") +
                field('IF TotalPages = 3 "Three" "Other"', True) + "</w:p>"
                "<w:p>" + literal("Name=") + field("REF Fruit", True) + "</w:p>"
                '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="2880"/></w:tblGrid>'
                '<w:tr><w:tc>' + line("12") + '</w:tc><w:tc><w:p>' + literal("Cell=") +
                field('IF a1 > 10 "High" "Low"', True) + '</w:p><w:p>' + literal("Math=") +
                cell + '</w:p></w:tc></w:tr></w:tbl>'
                "<w:p>" + br + literal("Pages=") + '<w:bookmarkStart w:id="2" w:name="TotalPages"/>' +
                field("NUMPAGES") + '<w:bookmarkEnd w:id="2"/></w:p>'
                '<w:p>' + literal("Fruit=") + '<w:bookmarkStart w:id="3" w:name="Fruit"/>' +
                literal("Orange") + '<w:bookmarkEnd w:id="3"/></w:p>' +
                line("Fourth") + section("nextPage", refs, (360,432)))
    elif case == "folio-bookmark":
        br = '<w:r><w:br w:type="page"/></w:r>'
        target = "SEQ Figure _RefTarget"
        value = complex_field("993", "=", field(target), "*2")
        body = ("<w:p>" + literal("Intro=") + field(r"SEQ Figure \r 8", True) + "</w:p>"
                "<w:p>" + br + literal("Forward=") + field(target + r" \* ROMAN", True) + "</w:p>"
                "<w:p>" + literal("Before=") + field(r"SEQ Figure \n") + "</w:p>"
                '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:tc>'
                '<w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr><w:p>' + literal("Cell=") +
                '<w:bookmarkStart w:id="17" w:name="_RefTarget"/>' + field(r"SEQ Figure \n") +
                '<w:bookmarkEnd w:id="17"/></w:p></w:tc></w:tr></w:tbl>'
                "<w:p>" + br + literal("Later=") + field(r"SEQ Figure \n") + "</w:p>"
                "<w:p>" + literal("Back=") + field(target) + "</w:p>"
                "<w:p>" + literal("Value=") + value + "</w:p>"
                "<w:p>" + literal("Repeat=") + field(r"SEQ Figure \c") + "</w:p>" +
                line("Fourth") + section("nextPage", [], (360,432)))
    elif case == "folio-running":
        chapter = field(r"SEQ item \c \* ROMAN", True)
        header = literal("H") + chapter + literal("/") + field(r"""PAGE \# "00'-'`Item`" """)
        footer = literal("F") + complex_field("993", "=", field(r"SEQ Item \c"), "*2")
        for name, kind, tag, text in (("Head","header","hdr",header),("Foot","footer","ftr",footer)):
            middle = '<w:p><w:pPr><w:jc w:val="center"/></w:pPr>' + text + '</w:p>'
            part(name,kind,f'<w:{tag} xmlns:w="{W}">{middle}</w:{tag}>')
        refs = [("header","default","Head"),("footer","default","Foot")]
        first = section("nextPage", refs, (360,432), 8)
        last = section("oddPage", [], (360,432), 1)
        br = '<w:r><w:br w:type="page"/></w:r>'
        choice = complex_field("991", "IF ", field("PAGE"), ' = 1 "Next',
                               field(r"SEQ Item \n"), '" "Reset', field(r"SEQ Item \r 12"), '"')
        body = ("<w:p>" + literal("Intro=") + field(r"SEQ Item \r 4", True) + "</w:p>"
                "<w:p>" + br + literal("Pair=") + field(r"SEQ Item \n") + literal("/") +
                field(r"SEQ Item \n", True) + "</w:p>" + line("Third", first, True) +
                "<w:p>" + literal("Fourth") + choice + "</w:p>"
                "<w:p>" + br + literal("Tail=") + field(r"SEQ Item \n") + "</w:p>" + last)
    elif case == "folio-locations":
        # Removing the first page adds a parity sheet. The physical total
        # stays four. In the restarted section only three 84pt lines fit.
        first = section("nextPage", [], (360,432), 7, fmt="upperRoman")
        last = section("oddPage", [], (360,432), 21, fmt="decimal")
        br = '<w:r><w:br w:type="page"/></w:r>'
        value = complex_field("993", "=", field(r"PAGE \* Arabic"), "*10+", field("SECTIONPAGES"))
        check = complex_field("991", "IF ", field("PAGE"), ' = 21 "Early" "Late"')
        end = complex_field("992", "=", field("PAGE"), "+", field("SECTIONPAGES"), "+", field("NUMPAGES"))
        def tall(content):
            return ('<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="1680" '
                    'w:lineRule="exact"/></w:pPr>' + content + '</w:p>')
        body = (line("First") + "<w:p>" + br + literal("Here=") + field("PAGE", True) + "</w:p>"
                '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:tc>'
                '<w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr><w:p>' +
                literal("Cell=") + value + "</w:p></w:tc></w:tr></w:tbl>"
                "<w:p><w:pPr>" + first + "</w:pPr>" + literal("Span=") + field("SECTIONPAGES") + "</w:p>" +
                tall(literal("Start=") + field("PAGE")) + tall(literal("Fourth")) +
                tall(literal("Check=") + check) + tall(literal("End=") + end) + last)
    elif case == "folio-branch":
        br = '<w:r><w:br w:type="page"/></w:r>'
        choice = complex_field("991", "IF ", field("NUMPAGES"), ' = 3 "Next',
                               field(r"SEQ Item \n"), '" "Reset', field(r"SEQ Item \r 20"), '"')
        body = (line("First") + "<w:p>" + br + literal("Base=") + field(r"SEQ Item \r 7", True) +
                "</w:p><w:p>" + literal("Pick=") + choice +
                "</w:p><w:p>" + literal("Repeat=") + field(r"SEQ Item \c", True) +
                "</w:p><w:p>" + br + literal("Value=") + field(r"""=12/2 \# "0'@'`Item`" """, True) +
                "</w:p><w:p>" + literal("Tail=") + field(r"SEQ Item \n", True) +
                "</w:p>" + line("Fourth") + section("nextPage", [], (360,432)))
    elif case == "folio-nested":
        br = '<w:r><w:br w:type="page"/></w:r>'
        total = field("NUMPAGES")
        amount = complex_field("994", "=", total, "+", field(r"SEQ Item \n"))
        result = complex_field("993", "=", amount, r'*2 \# "000"')
        twice = complex_field("992", "=", total, "*2")
        branch = complex_field("991", "IF ", twice, ' >= 6 "Long" "Short"')
        body = ("<w:p>" + literal("Intro=") + field(r"SEQ Item \r 9", True) + "</w:p>"
                "<w:p>" + br + literal("Result=") + result +
                "</w:p><w:p>" + literal("Repeat=") + field(r"SEQ Item \c", True) +
                "</w:p><w:p>" + br + literal("Branch=") + branch +
                "</w:p>" + line("Fourth") + section("nextPage", [], (360,432)))
    elif case == "folio-sequences":
        br = '<w:r><w:br w:type="page"/></w:r>'
        body = ("<w:p>" + literal("Intro=") + field(r"SEQ Figure \r 9", True) + "</w:p>"
                "<w:p>" + br + literal("Next=") + field(r"SEQ figure \* ROMAN") + "</w:p>"
                '<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:tc>'
                '<w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr><w:p>' +
                literal("Cell=") + field(r"SEQ Figure \n", True) + "</w:p></w:tc></w:tr></w:tbl>"
                "<w:p>" + br + literal("Ref=") + field(r"""NUMPAGES \# "00' Fig '`Figure`" """, True) +
                "</w:p><w:p>" + literal("Value=") + field(r"""=12/2 \# "0'@'`figure`" """) +
                "</w:p>" + line("Fourth") + section("nextPage", [], (360,432)))
    elif case in FIELD_CASES or case == "folio-body":
        if conditional:
            page, total, count = map(field, ("PAGE", "NUMPAGES", "SECTIONPAGES"))
            if case in REGIONAL:
                if case == "folio-regional":
                    part("settings", "settings", f'<w:settings xmlns:w="{W}"><w:decimalSymbol w:val=","/>'
                                             '<w:listSeparator w:val=";"/></w:settings>')
                header = literal("H") + complex_field("991", "=SUM(1.234,25;", page, r') \# "0.000,00"')
                amount = complex_field("994", "=", page, r'+7,5 \# "0,00"')
                footer = (complex_field("992", "IF ", amount, ' >= 10,50 "Late" "Early"')
                          + literal("/") + field(r"NUMPAGES \# 00,0"))
            elif case == "folio-decimals":
                header = literal("D") + complex_field(
                    "991", "=(", page, r"-3)/4 \# " + '"+0.00;(0.00);\'zero\'"')
                footer = (literal("R") + complex_field("992", "=", page, "/", total, r" \# 0.0x")
                          + literal("/") + complex_field("993", "=", count, r" /8 \# 0.0"))
            elif case == "folio-arithmetic":
                parity = complex_field("995", "=MO", "D(", page, ",2)")
                header = literal("[") + complex_field("991", "IF ", parity,
                        ' = 1 "Odd-', page, '" "Even-', page, '"') + literal("]")
                remaining = complex_field("994", "=", total, "-", page)
                padded = complex_field("994", "=", total, "-", page, r" \# 00")
                doubled = complex_field("993", "=", count, r"*2 \# 00")
                footer = complex_field("992", "IF ", remaining, ' > 0 "More-', padded,
                                            '" "End"') + literal("/") + doubled
            else:
                last = complex_field("993", "IF ", page, " = ", total, ' "Last-', page,
                                         '" "Mid-', page, '/', total, '"')
                header = literal("[") + complex_field("991", "I", "F ", page,
                                                           ' = 1 "A&B-', total, '" "', last, '"') + literal("]")
                footer = complex_field("992", "IF ", count, ' > 2 "Long-', count,
                                           '" "Short-', count, '"') + literal("/") + page
        elif pictures:
            header = (literal("P[") + field("PAGE \\# \"'A&B'000\"", True) + literal("]/")
                      + field("NUMPAGES \\# \"'of '00\"") + literal("-S") + field(r"SECTIONPAGES \# 00") + literal("!"))
            footer = literal("F") + field("PAGE") + literal("+") + field(r"PAGE \# 00.00") + literal(".")
        else:
            header = (literal("P[") + field("PAGE") + literal("]/") + field(r"NUMPAGES \* Arabic" if arabic else "NUMPAGES", True)
                      + literal("-S") + field("SECTIONPAGES") + literal("!"))
            footer = literal("F") + field(r"PAGE \* Arabic", True) + literal("+") + field(r"PAGE \* roman") + literal(".")
        for name, kind, tag, text in (("Head","header","hdr",header),("Foot","footer","ftr",footer)):
            middle = f'<w:p><w:pPr><w:jc w:val="center"/></w:pPr>{text}</w:p>'
            if case == "folio-body":
                if tag == "hdr":
                    middle = middle.replace('<w:r><w:t>997</w:t>', '<w:r><w:rPr><w:b/><w:color w:val="176C42"/></w:rPr><w:t>997</w:t>')
                    middle = ('<w:p><w:pPr><w:tabs><w:tab w:val="bar" w:pos="1200"/><w:tab w:val="center" w:pos="2400"/>'
                              '<w:tab w:val="right" w:pos="4800"/></w:tabs>'
                              '<w:spacing w:after="60" w:line="320" w:lineRule="exact"/>'
                              '<w:ind w:left="360" w:hanging="120"/><w:jc w:val="left"/></w:pPr>'
                              '<w:r><w:rPr><w:b/><w:color w:val="8C2438"/><w:sz w:val="26"/></w:rPr>'
                              '<w:t>Atlas</w:t></w:r>'
                              '<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Times New Roman" w:eastAsia="SimSun" w:cs="Courier New"/>'
                              '<w:lang w:val="en-US" w:eastAsia="zh-CN"/></w:rPr><w:tab/><w:t>NΩ文</w:t></w:r>'
                              '<w:r><w:rPr><w:rFonts w:ascii="Arial" w:cs="Courier New"/><w:bCs/><w:szCs w:val="20"/><w:cs/></w:rPr><w:t>Z</w:t></w:r>'
                              '<w:r><w:tab/><w:t>East</w:t></w:r></w:p>') + middle
                else:
                    middle += ('<w:p><w:pPr><w:tabs><w:tab w:val="bar" w:pos="2400"/></w:tabs><w:spacing w:before="80" w:line="280" w:lineRule="atLeast"/><w:ind w:right="240"/><w:jc w:val="right"/></w:pPr>'
                               '<w:r><w:rPr><w:i/><w:color w:val="204982"/><w:sz w:val="22"/></w:rPr>'
                               '<w:t>Ledger</w:t></w:r></w:p>')
            part(name,kind,f'<w:{tag} xmlns:w="{W}">{middle}</w:{tag}>')
        refs = [("header","default","Head"),("footer","default","Foot")]
        a = section("nextPage",refs,(360,432),None if conditional else 9 if pictures else 3,
                    fmt=None if conditional else "upperRoman")
        if case == "folio-body":
            following = "oddPage"
        b = section(following,[],(360,432),11 if restart else None,fmt=None if conditional else "decimal")
        opening = line("Second") if omit_first else line("First")+line("Second",new=True)
        fourth = line("Fourth")
        if case == "folio-body":
            # Both result strings are intentionally stale. Force the field
            # in the table to span two instruction runs.
            simple = field(r"NUMPAGES \# 00", True).replace("<w:r>", "<w:r><w:rPr><w:b/></w:rPr>")
            opening = opening.replace("Second</w:t></w:r>", "Second/</w:t></w:r>"+simple)
            count = field(r"NUMPAGES \* ROMAN")
            fourth = ('<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid>'
                      '<w:tr><w:tc><w:p>'+literal("Fourth/")+count+'</w:p></w:tc></w:tr></w:tbl>')
        body = opening+line("Third",a,True)+fourth+line("Fifth",new=True)+b
    else:
        part("settings","settings",f'<w:settings xmlns:w="{W}"><w:evenAndOddHeaders/></w:settings>')
        running("Recto","header","right","complex")
        running("Verso","header","left","simple")
        running("Title","header","center","simple")
        running("Odd","footer","left","simple")
        running("Even","footer","right","complex")
        running("Intro","footer","center",None)
        running("Chapter","header","left","complex")
        first = section("nextPage",[("header","default","Recto"),("header","even","Verso"),
                                   ("header","first","Title"),("footer","default","Odd"),
                                   ("footer","even","Even"),("footer","first","Intro")], (360,432),7,True)
        second = section("oddPage",[("header","default","Chapter")],(432,324),21,True)
        last = section("evenPage",[],(360,450))
        body = (line("Cover")+line("Prelude",first,True)+line("North")+line("East",second,True)
                +line("South")+line("Overview",new=True)+line("Closing",new=True)+last)
    files["word/document.xml"] = f'<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}</w:body></w:document>'
    files["_rels/.rels"] = f'<Relationships xmlns="{PKG}"><Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>'
    files["word/_rels/document.xml.rels"] = f'<Relationships xmlns="{PKG}">{"".join(links)}</Relationships>'
    files["[Content_Types].xml"] = f'<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">{"".join(types)}</Types>'
    raw = BytesIO()
    with ZipFile(raw,"w") as z:
        for name, xml in files.items():
            info = ZipInfo(name)
            info.create_system = 0
            z.writestr(info,xml)
    return raw.getvalue()


BREAK_STAGES = {
    "pending": (["North","MidSouth"], [("ins","Ada"),("del","Ben")]),
    "partial": (["NorthMidSouth"], [("del","Ben")]),
    "rejected": (["NorthMid","South"], []),
    "accepted": (["North","MidSouth"], []),
}


def break_document(package, stage):
    w = "{"+W+"}"
    with ZipFile(BytesIO(package)) as archive:
        root = ET.fromstring(archive.read("word/document.xml"))
    sections = list(root.iter(w+"sectPr"))
    assert [int(s.find(w+"pgNumType").get(w+"start")) for s in sections] == [1,11]
    pages, changes = BREAK_STAGES[stage]
    body = root.find(w+"body")
    stream = []
    marks = []
    for paragraph in body.findall(w+"p"):
        for child in paragraph:
            tag = child.tag.removeprefix(w)
            if tag in ("del","ins"):
                marks.append((tag,child.get(w+"author")))
                assert child.get(w+"date") == "2026-02-03T08:00:00+00:00"
                assert [br.get(w+"type") for br in child.iter(w+"br")] == ["page"]
                assert not list(child.iter(w+"delText")) and not list(child.iter(w+"t"))
            for item in child.iter():
                if item.tag == w+"t":
                    stream.append(item.text or "")
                elif item.tag == w+"br":
                    assert item.get(w+"type") == "page"
                    stream.append({"ins":"+","del":"-"}.get(tag,"|"))
        if paragraph.find(w+"pPr/"+w+"sectPr") is not None:
            stream.append("#")
    assert marks == changes
    expected = {"pending":"North+Mid-South", "partial":"NorthMid-South"}.get(stage,"|".join(pages))
    assert "".join(stream) == expected + "#Closing", (stage,stream)
    return marks


def break_pages(pdf, stage):
    texts, _ = BREAK_STAGES[stage]
    expected = [(f"Title{i}", text, "Intro") for i, text in enumerate(texts,1)]
    expected.append(("Title11","Closing","Intro"))
    return check_pages(pdf,expected,False,fields=True)


def nested_codes(doc, w):
    # Recover the instruction tree directly from sibling runs. A repeated
    # operand, a lost end marker or an operand in the result must all fail.
    stack, roots = [], []
    in_result = False
    for node in doc.iter():
        if node.tag == w+"fldChar":
            kind = node.get(w+"fldCharType")
            if kind == "begin":
                assert node.get(w+"dirty") == "true" and not in_result
                stack.append("")
            elif kind == "separate":
                assert len(stack) == 1 and not in_result
                in_result = True
            else:
                assert kind == "end" and stack
                current = stack.pop()
                if stack:
                    stack[-1] += "{" + current + "}"
                else:
                    assert in_result
                    in_result = False
                    roots.append(current)
        elif node.tag == w+"instrText":
            assert stack and not in_result
            stack[-1] += node.text or ""
        elif node.tag == w+"t" and stack:
            assert not node.text
    assert not stack
    return roots


def check_inline(doc, case):
    w = "{" + W + "}"
    fields = list(doc.iter(w+"fldSimple"))
    assert all(f.get(w+"dirty") == "true" and not "".join(f.itertext()) for f in fields)
    codes = [f.get(w+"instr").strip() for f in fields]
    if case == "folio-crossrefs":
        assert codes == [r"REF Tip \r \p",r"REF Tip \n \p",r"REF Tip \r \p",
                         r"REF Tip \w \p",r"REF Tip \w \t","REF Tip"], codes
        assert not nested_codes(doc,w)
        opening, = doc.iter(w+"bookmarkStart")
        closing, = doc.iter(w+"bookmarkEnd")
        assert opening.get(w+"name") == "Tip" and opening.get(w+"id") == closing.get(w+"id")
        target, = [p for p in doc.iter(w+"p") if opening in list(p)]
        assert closing in list(target) and target.find(".//"+w+"ilvl").get(w+"val") == "1"
        text, = target.iter(w+"t")
        nodes = list(target.iter())
        assert nodes.index(opening) < nodes.index(text) < nodes.index(closing)
        assert text.text in {"Leaf","Lea"}
        return
    if case == "folio-ranges":
        assert codes == [r"REF Fees \p", "=SUM(LEFT)", "=PRODUCT(LEFT)", "=SUM(ABOVE)",
                         "=AVERAGE(ABOVE)", "=SUM(A2:B3)", r"REF Fees \p",
                         "=SUM(Fees R2C1:R3C2)", "=Fees A2*2", "=SUM(Fees R2)",
                         "=SUM(Fees C2)", "=SUM(Fees C2:C2)"], codes
        assert not nested_codes(doc,w)
        rows = list(doc.iter(w+"tr"))
        headers = [row.find(w+"trPr/"+w+"tblHeader") for row in rows]
        assert [h is not None for h in headers] == [True,False,False,False]
        assert headers[0].get(w+"val","true") in {"1","true","on"}
        cells = list(doc.iter(w+"tc"))
        assert len(cells) == 12
        for cell,field in zip((cells[i] for i in (5,8,9,10,11)),fields[1:6],strict=True):
            assert list(cell.iter(w+"fldSimple")) == [field]
        first, = doc.iter(w+"bookmarkStart")
        last, = doc.iter(w+"bookmarkEnd")
        assert first.get(w+"name") == "Fees" and first.get(w+"id") == last.get(w+"id")
        opening, closing = list(cells[0].iter()), list(cells[-1].iter())
        assert first in opening and last in closing
        assert opening.index(first) < opening.index(cells[0].find(".//"+w+"t"))
        assert closing.index(last) > closing.index(fields[5])
        return
    if case == "folio-references":
        assert codes == ["REF Fruit","NUMPAGES"]
        assert nested_codes(doc,w) == ['IF TotalPages = 3 "Three" "Other"',
                                       'IF a1 > 10 "High" "Low"', 'IF {=A1*2} = 24 "Double" "Changed"']
        assert nested_codes(doc.find(".//"+w+"tbl"), w) == nested_codes(doc,w)[1:]
        start, fruit = doc.iter(w+"bookmarkStart")
        assert [n.get(w+"name") for n in [start,fruit]] == ["TotalPages","Fruit"]
        ends = list(doc.iter(w+"bookmarkEnd"))
        assert [n.get(w+"id") for n in ends] == [n.get(w+"id") for n in [start,fruit]]
        for opening,closing in zip((start,fruit),ends,strict=True):
            paragraph, = (p for p in doc.iter(w+"p") if opening in list(p))
            content = list(paragraph)
            i = content.index(opening)
            assert content[i+2] is closing
            if opening is start:
                assert content[i+1] is fields[1]
            else:
                assert content[i+1].find(w+"t").text == "Orange"
        return
    if case == "folio-bookmark":
        assert codes == [r"SEQ Figure _RefTarget \* ROMAN", *[r"SEQ Figure \n"] * 3,
                         "SEQ Figure _RefTarget", r"SEQ Figure \c"]
        assert nested_codes(doc, w) == ["={SEQ Figure _RefTarget}*2"]
        starts = list(doc.iter(w+"bookmarkStart"))
        ends = list(doc.iter(w+"bookmarkEnd"))
        assert len(starts) == len(ends) == 1
        start, end = starts[0], ends[0]
        assert start.get(w+"name") == "_RefTarget" and start.get(w+"id") == end.get(w+"id")
        cell = list(doc.find(".//"+w+"tc/"+w+"p"))
        i = cell.index(fields[2])
        assert cell[i-1:i+2] == [start, fields[2], end]
        return
    if case == "folio-running":
        assert codes == [r"SEQ Item \n"] * 3
        assert nested_codes(doc, w) == [r'IF {PAGE} = 1 "Next{SEQ Item \n}" "Reset{SEQ Item \r 12}"']
        assert [n.get(w+"start") for n in doc.iter(w+"pgNumType")] == ["8", "1"]
        return
    if case == "folio-locations":
        assert codes == ["PAGE", "SECTIONPAGES", "PAGE"]
        assert nested_codes(doc, w) == [
            r'={PAGE \* Arabic}*10+{SECTIONPAGES}',
            'IF {PAGE} = 21 "Early" "Late"',
            '={PAGE}+{SECTIONPAGES}+{NUMPAGES}']
        assert nested_codes(doc.find(".//"+w+"tc"), w) == [r'={PAGE \* Arabic}*10+{SECTIONPAGES}']
        assert [(n.get(w+"fmt"), n.get(w+"start")) for n in doc.iter(w+"pgNumType")] == [
            ("upperRoman", "7"), ("decimal", "21")]
        return
    if case == "folio-nested":
        assert codes == [r"SEQ Item \c"]
        assert nested_codes(doc, w) == [
            r'={={NUMPAGES}+{SEQ Item \n}}*2 \# "000"',
            'IF {={NUMPAGES}*2} >= 6 "Long" "Short"']
        return
    if case == "folio-branch":
        assert codes == [r"SEQ Item \r 7", r"SEQ Item \c",
                         r"""=12/2 \# "0'@'`Item`" """.strip(), r"SEQ Item \n"]
        assert nested_codes(doc, w) == [r'IF {NUMPAGES} = 3 "Next{SEQ Item \n}" "Reset{SEQ Item \r 20}"']
        return
    assert codes == [
        r"SEQ figure \n \* ROMAN", r"SEQ Figure \n",
        r"""NUMPAGES \# "00' Fig '`Figure`" """.strip(),
        r"""=12/2 \# "0'@'`figure`" """.strip()]
    assert doc.find(".//"+w+"tc//"+w+"fldSimple") is fields[1]
    assert not list(doc.iter(w+"instrText"))


INLINE_CONTROLS = {
    "folio-crossrefs": [
        ("crossref-template", 'w:val="Part %1."', 'w:val="%1."'),
        ("crossref-counter", 'w:val="%2)"', 'w:val="%1)"'),
        ("crossref-context", r"REF Tip \r \p", r"REF Tip \w \p"),
        ("crossref-suffix", r"REF Tip \n \p", r"REF Tip \n"),
        ("crossref-trim", r"REF Tip \w \t", r"REF Tip \w"),
        ("crossref-target", 'w:name="Tip"', 'w:name="Lost"'),
    ],
    "folio-ranges": [
        ("range-row", "=SUM(Fees R2)", "=SUM(Fees R3)"),
        ("range-axis", "=SUM(Fees C2)", "=SUM(Fees C2:C2)"),
        ("range-position", r"REF Fees \p", "REF Fees"),
        ("range-header", "<w:tblHeader/>", '<w:tblHeader w:val="0"/>'),
        ("range-direction", "=SUM(LEFT)", "=SUM(RIGHT)"),
        ("range-product", "=PRODUCT(LEFT)", "=SUM(LEFT)"),
        ("range-top", "=SUM(ABOVE)", "=SUM(BELOW)"),
        ("range-rectangle", "A2:B3", "A1:B3"),
        ("range-qualified", "Fees R2C1:R3C2", "Fees R2C2:R3C2"),
        ("range-owner", 'w:name="Fees"', 'w:name="Other"'),
    ],
    "folio-references": [
        ("reference-forward", "> 3<", "> 4<"),
        ("reference-cell", "> a1<", "> b1<"),
        ("reference-formula", "=A1*2", "=A2*2"),
        ("reference-header", "> 2<", "> 4<"),
        ("reference-footer", ">REF Fruit<", ">REF Other<"),
        ("reference-name", 'w:name="Fruit"', 'w:name="Root"'),
    ],
    "folio-bookmark": [
        ("bookmark-name", 'w:name="_RefTarget"', 'w:name="Other"'),
        ("bookmark-unpaired", 'bookmarkEnd w:id="0"', 'bookmarkEnd w:id="17"'),
        ("bookmark-forward", r"_RefTarget \* ROMAN", r"Other \* ROMAN"),
        ("bookmark-formula", ">SEQ Figure _RefTarget<", ">SEQ Figure Other<"),
        ("bookmark-write", r"SEQ Figure \n", r"SEQ Figure \c"),
    ],
    "folio-running": [
        ("running-header-write", r"SEQ item \c", r"SEQ item \n"),
        ("running-foreign-counter", "`Item`", "`Other`"),
        ("running-footer-write", r"SEQ Item \c", r"SEQ Item \n"),
        ("running-advance", r"SEQ Item \n", r"SEQ Item \c"),
        ("running-reset", r"SEQ Item \r 12", r"SEQ Item \r 11"),
        ("running-page", ">PAGE<", ">NUMPAGES<"),
    ],
    "folio-locations": [
        ("location-wrong-section", ">SECTIONPAGES<", ">NUMPAGES<"),
        ("location-wrong-operand", r"PAGE \* Arabic", "NUMPAGES"),
        ("location-wrong-restart", 'w:start="21"', 'w:start="12"'),
        ("location-stale-total", ">NUMPAGES<", ">SECTIONPAGES<"),
    ],
    "folio-branch": [
        ("branch-wrong-count", " 3</w:instrText>", " 4</w:instrText>"),
        ("branch-wrong-reset", r"SEQ Item \r 20", r"SEQ Item \r 2"),
        ("branch-wrong-next", r"SEQ Item \n", r"SEQ Item \c"),
        ("branch-missing-repeat", r"SEQ Item \c", r"SEQ Item \n"),
    ],
    "folio-nested": [
        ("nested-missing-end", 'w:fldCharType="end"', 'w:fldCharType="separate"'),
        ("nested-wrong-operand", ">NUMPAGES<", ">PAGE<"),
        ("nested-wrong-test", " 6</w:instrText>", " 4</w:instrText>"),
        ("nested-frozen", 'w:dirty="true"', 'w:dirty="false"'),
    ],
    "folio-sequences": [
        ("sequence-repeat-instead-of-next", r"SEQ Figure \n", r"SEQ Figure \c"),
        ("sequence-wrong-reference", "`Figure`", "`Other`"),
        ("sequence-stale-cache", "</w:fldSimple>", "<w:r><w:t>996</w:t></w:r></w:fldSimple>"),
        ("sequence-frozen", 'w:dirty="true"', 'w:dirty="false"'),
    ],
}


def inline_controls(data, case):
    with ZipFile(BytesIO(data)) as package:
        parts = {n: package.read(n) for n in package.namelist()}
    for name, old, new in INLINE_CONTROLS[case]:
        part, = [n for n, data in parts.items() if old.encode() in data]
        damaged = BytesIO()
        with ZipFile(damaged, "w") as package:
            for path, payload in parts.items():
                if path == part:
                    payload = payload.replace(old.encode(), new.encode(), 1)
                package.writestr(path, payload)
        try:
            check_fields(damaged.getvalue(), True, case)
        except AssertionError:
            yield name
        else:
            raise AssertionError(name)


def check_fields(raw, edited, case, *, resaved=False):
    if case in INLINE_CONTROLS:
        if not edited:
            assert raw == source(case)
            return
        with ZipFile(BytesIO(raw)) as z:
            doc = ET.fromstring(z.read("word/document.xml"))
            if case == "folio-crossrefs":
                w = "{"+W+"}"
                items = list(doc.iter(w+"numPr"))
                assert [node.find(w+"ilvl").get(w+"val") for node in items] in (["0","1"],["0","0","1"])
                num_id, = {node.find(w+"numId").get(w+"val") for node in items}
                nums = ET.fromstring(z.read("word/numbering.xml"))
                instance, = [n for n in nums.iter(w+"num") if n.get(w+"numId")==num_id]
                assert instance.find(w+"lvlOverride") is None
                ref = instance.find(w+"abstractNumId").get(w+"val")
                rule, = [n for n in nums.iter(w+"abstractNum") if n.get(w+"abstractNumId")==ref]
                assert [(n.get(w+"ilvl"), *(n.find(w+tag).get(w+"val") for tag in ("start","numFmt","lvlText")))
                        for n in rule.iter(w+"lvl")] == [
                    ("0","1","decimal","Part %1."), ("1","1","lowerLetter","%2)")]
            if case == "folio-references":
                links = {r.get("Id"):r.get("Target") for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
                check_running_parts(z, list(doc.iter("{"+W+"}sectPr")), links, [
                    ("header", [('IF TotalPages > 2 "Long" "Short"',)]),
                    ("footer", [('IF "{REF Fruit}" = "Or*" "Citrus" "Other"',)])])
            if case == "folio-running":
                links = {r.get("Id"):r.get("Target") for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
                check_running_parts(z, list(doc.iter("{"+W+"}sectPr")), links, [
                    ("header", ["H", (r"SEQ item \c \* ROMAN",), "/", (r"""PAGE \# "00'-'`Item`" """.strip(),)]),
                    ("footer", ["F", (r"={SEQ Item \c}*2",)])])
        check_inline(doc, case)
        return
    pictures = case == "folio-pictures"
    conditional = case in CONDITIONAL
    w = "{"+W+"}"
    with ZipFile(BytesIO(raw)) as z:
        doc = ET.fromstring(z.read("word/document.xml"))
        sections = list(doc.iter(w+"sectPr"))
        assert len(sections) == 2
        numbers = [node.find(w+"pgNumType") for node in sections]
        if conditional:
            assert numbers == [None, None]
        else:
            assert [(n.get(w+"fmt"), n.get(w+"start")) for n in numbers] == [("upperRoman","9" if pictures else "3"), ("decimal",None)]
        assert [t.text for t in doc.iter(w+"t")] == ["First","Second","Third","Fourth","Fifth"][int(edited):]
        assert [t.text for p in doc.iter(w+"p") if p.find(w+"pPr/"+w+"sectPr") is not None
                for t in p.iter(w+"t")] == ["Third"]
        assert [n.get(w+"type") for n in doc.iter(w+"br")] == ["page"] * (2 if edited else 3)
        if not edited and not resaved:
            assert raw == source(case)
            return
        links = {r.get("Id"):r.get("Target") for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
        if case in REGIONAL:
            settings = ET.fromstring(z.read("word/settings.xml"))
            assert [(node.tag, node.get(w+"val")) for node in settings if node.tag in (w+"decimalSymbol", w+"listSeparator")] == [
                (w+"decimalSymbol", ","), (w+"listSeparator", ";")]
        codes = [
            ("header", ["H", (r'=SUM(1.234,25;{PAGE}) \# "0.000,00"',)]),
            ("footer", [(r'IF {={PAGE}+7,5 \# "0,00"} >= 10,50 "Late" "Early"',), "/", (r'NUMPAGES \# "00,0"',)]),
        ] if case in REGIONAL else [
            ("header", ["D", ('=({PAGE}-3)/4 \\# "+0.00;(0.00);\'zero\'"',)]),
            ("footer", ["R", (r'={PAGE}/{NUMPAGES} \# "0.0x"',), "/", (r'={SECTIONPAGES} /8 \# "0.0"',)]),
        ] if case == "folio-decimals" else [
            ("header", ["[", ('IF {=MOD({PAGE},2)} = 1 "Odd-{PAGE}" "Even-{PAGE}"',), "]"]),
            ("footer", [(r'IF {={NUMPAGES}-{PAGE}} > 0 "More-{={NUMPAGES}-{PAGE} \# "00"}" "End"',),
                        "/", (r'={SECTIONPAGES}*2 \# "00"',)]),
        ] if case == "folio-arithmetic" else [
            ("header", ["[", ('IF {PAGE} = 1 "A&B-{NUMPAGES}" "{IF {PAGE} = {NUMPAGES} "Last-{PAGE}" "Mid-{PAGE}/{NUMPAGES}"}"',), "]"]),
            ("footer", [('IF {SECTIONPAGES} > 2 "Long-{SECTIONPAGES}" "Short-{SECTIONPAGES}"',), "/", ("PAGE",)]),
        ] if conditional else [
            ("header",["P[",("PAGE \\# \"'A&B'000\"",),"]/",("NUMPAGES \\# \"'of '00\"",),"-S",(r'SECTIONPAGES \# "00"',),"!"]),
            ("footer",["F",("PAGE",),"+",(r'PAGE \# "00.00"',),"."]),
        ] if pictures else [
            ("header",["P[",("PAGE",),"]/",(r"NUMPAGES \* Arabic",),"-S",("SECTIONPAGES",),"!"]),
            ("footer",["F",(r"PAGE \* Arabic",),"+",(r"PAGE \* roman",),"."]),
        ]
        check_running_parts(z, sections, links, codes)


def check_running_parts(z, sections, links, codes):
    w = "{"+W+"}"
    for kind, expected in codes:
        ref, = sections[0].findall(w+kind+"Reference")
        assert ref.get(w+"type") == "default" and all(s.find(w+kind+"Reference") is None for s in sections[1:])
        root = ET.fromstring(z.read("word/"+links[ref.get("{"+R+"}id")]))
        assert root.find(".//"+w+"jc").get(w+"val") == "center"
        runs = []
        stack = []
        for node in root.iter():
            if node.tag == w+"fldChar":
                if node.get(w+"fldCharType") == "begin":
                    stack.append("")
                else:
                    assert node.get(w+"fldCharType") == "end" and stack and stack[-1]
                    code = stack.pop().strip()
                    if stack:
                        stack[-1] += "{"+code+"}"
                    else:
                        runs.append((code,))
            elif node.tag == w+"instrText":
                assert stack
                stack[-1] += node.text
            elif node.tag == w+"t":
                assert not stack
                runs.append(node.text)
        assert not stack and runs == expected, (kind, runs)


def check_source(raw, edited, *, split=False):
    assert not (split and edited)
    if not edited and not split:
        assert raw == source()
    w = "{"+W+"}"
    with ZipFile(BytesIO(raw)) as z:
        doc = ET.fromstring(z.read("word/document.xml"))
        settings = ET.fromstring(z.read("word/settings.xml"))
        assert settings.find(w+"evenAndOddHeaders") is not None
        links = {r.get("Id"):r.get("Target") for r in ET.fromstring(z.read("word/_rels/document.xml.rels"))}
        sections = list(doc.iter(w+"sectPr"))
        assert [s.find(w+"type").get(w+"val") for s in sections] == ["nextPage","oddPage","evenPage"]
        assert [s.find(w+"titlePg") is not None for s in sections] == [True, True, False]
        assert [int(n.get(w+"start")) for n in doc.iter(w+"pgNumType")] == [7,31 if edited else 21]
        assert [s.find(w+"pgNumType") is None for s in sections] == [False,False,True]
        assert [t.text for p in doc.iter(w+"p") if p.find(w+"pPr/"+w+"sectPr") is not None
                for t in p.iter(w+"t")] == ["Prelude","East"]
        assert [t.text for t in doc.iter(w+"t")] == (["Co","ver"] if split else [] if edited else ["Cover"]) + [
            "Prelude","North","East","South","Overview","Closing"]
        assert [n.get(w+"type") for n in doc.iter(w+"br")] == ["page"]*(5 if split else 3 if edited else 4)
        roles = []
        for section in sections:
            found = {}
            for kind in ("header","footer"):
                for ref in section.findall(w+kind+"Reference"):
                    part = ET.fromstring(z.read("word/"+links[ref.get("{"+R+"}id")]))
                    key = kind+"-"+ref.get(w+"type")
                    assert key not in found
                    text = [n.text or "" for n in part.iter(w+"t")]
                    code = "".join(n.text or "" for n in part.iter(w+"instrText"))
                    code += "".join(n.get(w+"instr","") for n in part.iter(w+"fldSimple"))
                    assert code.strip() == ("" if text[0]=="Intro" else "PAGE")
                    if edited or split:
                        assert len(text) == 1, "cached PAGE exported as text"
                    found[key] = text[0]
            roles.append(found)
        assert roles == [{"header-default":"Recto","header-first":"Title","header-even":"Verso",
                          "footer-default":"Odd","footer-even":"Even","footer-first":"Intro"},
                         {"header-default":"Chapter"},{}], "wrong running text inheritance"


def field_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("P[III]/4-S2!", "Second", "F3+iii."),
        ("P[IV]/4-S2!", "Third", "F4+iv."),
        ("P[5]/4-S2!", "Fourth", "F5+v."),
        ("P[6]/4-S2!", "Fifth", "F6+vi."),
    ] if edited else [
        ("P[III]/5-S3!", "First", "F3+iii."),
        ("P[IV]/5-S3!", "Second", "F4+iv."),
        ("P[V]/5-S3!", "Third", "F5+v."),
        ("P[6]/5-S2!", "Fourth", "F6+vi."),
        ("P[7]/5-S2!", "Fifth", "F7+vii."),
    ]
    return check_pages(pdf, expected, edited, fields=True, libreoffice=libreoffice)


def regional_contents(pdf, edited, *, libreoffice=False):
    names = ["First", "Second", "Third", "Fourth", "Fifth"][int(edited):]
    amounts = ["H1.235,25", "H1.236,25", "H1.237,25", "H1.238,25", "H1.239,25"]
    expected = [(amounts[i], name, ("Early" if i < 2 else "Late") + f"/0{len(names)},0")
                for i, name in enumerate(names)]
    cache = "" if edited else "991"
    if libreoffice and f"H1{cache}" in pdf[0].get_text() and f"1Late/{len(names)}" in pdf[0].get_text():
        observed = [(f"H{i}{cache}", name, f"{i}Late/{len(names)}") for i, name in enumerate(names, 1)]
        result = check_pages(pdf, observed, edited, fields=True)
        result.update(result="different", differences=[
            "leaked_operands", "wrong_condition", "missing_number_format",
            "missing_arithmetic" if edited else "cached_arithmetic"])
        return result
    return check_pages(pdf, expected, edited, fields=True)


def decimal_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("D(0.50)", "Second", "R0.25/0.3"),
        ("D(0.25)", "Third", "R0.50/0.3"),
        ("Dzero", "Fourth", "R0.75/0.3"),
        ("D+0.25", "Fifth", "R1.00/0.3"),
    ] if edited else [
        ("D(0.50)", "First", "R0.20/0.4"),
        ("D(0.25)", "Second", "R0.40/0.4"),
        ("Dzero", "Third", "R0.60/0.4"),
        ("D+0.25", "Fourth", "R0.80/0.3"),
        ("D+0.50", "Fifth", "R1.00/0.3"),
    ]
    cache, ratio, section = ("", "", "") if edited else ("991", "992", "996993")
    if libreoffice and f"D1{cache}" in pdf[0].get_text():
        alternate = [
            (f"D{i}{cache}", body, f"R{i}{len(expected)}{ratio}/{section}")
            for i, (_, body, _) in enumerate(expected, 1)
        ]
        result = check_pages(pdf, alternate, edited, fields=True)
        result.update(result="different", differences=[
            "leaked_operands", "missing_number_format",
            "missing_arithmetic" if edited else "cached_arithmetic"])
        return result
    return check_pages(pdf, expected, edited, fields=True)


def arithmetic_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("[Odd-1]", "Second", "More-03/04"),
        ("[Even-2]", "Third", "More-02/04"),
        ("[Odd-3]", "Fourth", "More-01/04"),
        ("[Even-4]", "Fifth", "End/04"),
    ] if edited else [
        ("[Odd-1]", "First", "More-04/06"),
        ("[Even-2]", "Second", "More-03/06"),
        ("[Odd-3]", "Third", "More-02/06"),
        ("[Even-4]", "Fourth", "More-01/04"),
        ("[Odd-5]", "Fifth", "End/04"),
    ]
    cache, product = ("", "") if edited else ("991", "996993")
    if libreoffice and f"[1{cache}]" in pdf[0].get_text():
        # Writer prints the inner operands twice in the footer and keeps
        # the first branch even on the last page.
        alternate = [
            (f"[{i}{cache}]", body, f"{len(expected)}{i}"*2+"More-/"+product)
            for i, (_, body, _) in enumerate(expected, 1)
        ]
        result = check_pages(pdf, alternate, edited, fields=True)
        result.update(result="different", differences=[
            "leaked_operands", "missing_end_branch",
            "missing_arithmetic" if edited else "cached_arithmetic"])
        return result
    return check_pages(pdf, expected, edited, fields=True)


def conditional_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("[A&B-4]", "Second", "Short-2/1"),
        ("[Mid-2/4]", "Third", "Short-2/2"),
        ("[Mid-3/4]", "Fourth", "Short-2/3"),
        ("[Last-4]", "Fifth", "Short-2/4"),
    ] if edited else [
        ("[A&B-5]", "First", "Long-3/1"),
        ("[Mid-2/5]", "Second", "Long-3/2"),
        ("[Mid-3/5]", "Third", "Long-3/3"),
        ("[Mid-4/5]", "Fourth", "Short-2/4"),
        ("[Last-5]", "Fifth", "Short-2/5"),
    ]
    prefix = "[]" if edited else "[991]"
    if libreoffice and prefix in pdf[0].get_text():
        footer = "Long-/" if edited else "996996996Long-/"
        alternate = [(prefix, body, footer+str(i)) for i, (_,body,_) in enumerate(expected,1)]
        result = check_pages(pdf, alternate, edited, fields=True)
        result.update(result="different", differences=["missing_if", "wrong_section_branch"] if edited else
                      ["cached_if", "leaked_sectionpages"])
        return result
    return check_pages(pdf, expected, edited, fields=True)


def picture_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("P[A&B009]/of 04-S02!", "Second", "FIX+09.00."),
        ("P[A&B010]/of 04-S02!", "Third", "FX+10.00."),
        ("P[A&B011]/of 04-S02!", "Fourth", "F11+11.00."),
        ("P[A&B012]/of 04-S02!", "Fifth", "F12+12.00."),
    ] if edited else [
        ("P[A&B009]/of 05-S03!", "First", "FIX+09.00."),
        ("P[A&B010]/of 05-S03!", "Second", "FX+10.00."),
        ("P[A&B011]/of 05-S03!", "Third", "FXI+11.00."),
        ("P[A&B012]/of 05-S02!", "Fourth", "F12+12.00."),
        ("P[A&B013]/of 05-S02!", "Fifth", "F13+13.00."),
    ]
    # Accept the observed Writer divergence only as a complete, separately
    # labelled outcome. A partially broken run must not match either set.
    if libreoffice and "P[IX]" in pdf[0].get_text():
        alternate = [
            ("P[IX]/IV-S!", "Second", "FIX+IX."),
            ("P[X]/IV-S!", "Third", "FX+X."),
            ("P[11]/4-S!", "Fourth", "F11+11."),
            ("P[12]/4-S!", "Fifth", "F12+12."),
        ] if edited else [
            ("P[IX]/V-S996!", "First", "FIX+IX."),
            ("P[X]/V-S996!", "Second", "FX+X."),
            ("P[XI]/V-S996!", "Third", "FXI+XI."),
            ("P[12]/5-S996!", "Fourth", "F12+12."),
            ("P[13]/5-S996!", "Fifth", "F13+13."),
        ]
        result = check_pages(pdf, alternate, edited, fields=True)
        result.update(result="different", differences=[
            "ignored_picture", "missing_sectionpages" if edited else "cached_sectionpages"])
        return result
    return check_pages(pdf, expected, edited, fields=True)


def contents(pdf, edited, *, split=False):
    # This oracle does not reuse either the production page counter or the
    # document's own cached fields. A blank must be blank in the raster too.
    expected = [
        ("Title7", "Prelude" if edited else "Cover", "Intro"),
        None if edited else ("Verso8", "Prelude", "Even8"),
        ("Title31" if edited else "Title21", "North", "Intro"),
        ("Verso32","East","Even32") if edited else ("Verso22","East","Even22"),
        None,
        ("Verso34","South","Even34") if edited else ("Verso24","South","Even24"),
        ("Chapter35","Overview","Odd35") if edited else ("Chapter25","Overview","Odd25"),
        ("Verso36","Closing","Even36") if edited else ("Verso26","Closing","Even26"),
    ]
    if split:
        assert not edited
        expected[:2] = [("Title7","Co","Intro"), ("Verso8","ver","Even8"),
                        ("Recto9","Prelude","Odd9"), None]
    return check_pages(pdf, expected, edited, split=split)


MIXED = dict(zip("NΩ文Z", (LATIN, HIGH, CJK, MONO), strict=True))
OUTER_TEXT = {"Atlas", *MIXED, "East", "Ledger"}


def check_bar(image, x, top, bottom, libreoffice, differences):
    # At 3x a 1 CSS pixel stroke should be two or three adjacent columns.
    # Use the final raster, so a white cover cannot pass as a visible bar.
    pixels = image.samples_mv
    columns = [i for i in range(3*x-12, 3*x+13)
               if max(pixels[3*top*image.stride+i:3*bottom*image.stride+i:image.stride]) < 210]
    if not columns and libreoffice:
        differences.add("missing_bar_" + str(x))
        return None
    assert 1 <= len(columns) <= 5 and columns[-1]-columns[0]+1 == len(columns), "missing running bar"
    center = (columns[0]+columns[-1]+1)/6
    assert abs(center-x) < 1.5, "misplaced running bar"
    return round(center,2)


def check_bands(extra, width, height, header, libreoffice, differences):
    assert set(extra) == {"top", "bottom"} | OUTER_TEXT, extra.keys()
    title, signature = extra["Atlas"], extra["Ledger"]
    top, bottom = title["bbox"][1], height - signature["bbox"][3]
    mixed = [extra[c] for c in MIXED]
    north = pymupdf.Rect(mixed[0]["bbox"])
    for prev, nxt in zip(mixed, mixed[1:]):
        assert abs(nxt["bbox"][0] - prev["bbox"][2]) < (3 if libreoffice else 1), "split mixed header"
        north |= pymupdf.Rect(nxt["bbox"])
    east = extra["East"]["bbox"]
    for char, family in MIXED.items():
        span = extra[char]
        if typeface(span["font"]) not in FACES[family]:
            if libreoffice and char in "ΩZ" and typeface(span["font"]) in FACES[LATIN]:
                differences.add("font_substitution_"+char)
            else:
                raise AssertionError(("running font", char, span["font"]))
    cs = extra["Z"]
    if not cs["flags"] & 16 or abs(cs["size"]-10) >= .4:
        assert libreoffice, "complex metrics"
        differences.add("ignored_complex_metrics")
    # Paper margin + indent - hanging indent, two paragraph stops,
    # then the right edge of the footer after its end indent.
    positions = [title["bbox"][0], (north[0]+north[2])/2, east[2], signature["bbox"][2]]
    anchors = [54,162,282,width-54]
    if libreoffice and abs(north.x0-102) < 1.5 and abs((east[0]+east[2])/2-162) < 1.5:
        differences.add("bar_consumed_tab")
        anchors[1:3] = positions[1:3]
    assert all(abs(x-ref) < 1.5 for x,ref in zip(positions, anchors, strict=True)), positions
    assert all(top < span[1] + 3 and span[3] < title["bbox"][3] + 3 for span in (north,east)), "wrapped tab"
    # The 13pt glyphs in the fixed 16pt line start 3pt lower in Writer.
    assert abs(top-(23 if libreoffice else 20)) < 3 and abs(bottom-20) < 3, "wrong running text distance"
    after = min(s["bbox"][1] for s in extra["top"]) - title["bbox"][3]
    before = signature["bbox"][1] - max(s["bbox"][3] for s in extra["bottom"])
    assert after > 0 and before > 0, "overlapping running paragraphs"
    assert title["flags"] & 16 and title["color"] == 0x8c2438 and abs(title["size"]-13) < .4, "header font"
    assert signature["flags"] & 2 and signature["color"] == 0x204982 and abs(signature["size"]-11) < .4, "footer font"

    # LibreOffice can merge all header glyphs into a single span. Match the
    # counter by its actual offset, even when another field has the same digit.
    spans = sorted(extra["top"], key=lambda s: s["bbox"][0])
    runs = [span for span in spans for _ in span["chars"]]
    first, end = header.index("]/")+2, header.index("-S")
    styled = [i for i, run in enumerate(runs) if run["color"] == 0x176c42 and run["flags"] & 16]
    if libreoffice and not styled:
        differences.add("missing_header_count_style")
    else:
        assert styled == list(range(first, end)), "count style"

    def style(span):
        return dict(color=f'{span["color"]:06X}', bold=bool(span["flags"] & 16),
                    italic=bool(span["flags"] & 2), points=round(span["size"], 2))

    return dict(positions_pt=[round(value, 2) for value in positions],
                top_pt=round(top, 2), bottom_pt=round(bottom, 2),
                header_gap_pt=round(after, 2), footer_gap_pt=round(before, 2),
                fonts={c:extra[c]["font"] for c in MIXED}, complex_style=style(cs),
                title=style(title), signature=style(signature), count=style(runs[first]))


def check_pages(pdf, expected, edited, *, fields=False, libreoffice=False, split=False, bands=False):
    assert len(pdf) == len(expected), "missing parity page"
    observed = []
    differences = set()
    for page, labels in zip(pdf, expected, strict=True):
        number = page.number+1
        portrait = 3 if split else 1 if edited else 2
        landscape_end = 6 if split else 4
        size = [360,432] if fields or number <= portrait else [432,324] if number <= landscape_end else [360,450]
        width, height = page.rect.width, page.rect.height
        assert abs(width-size[0]) < 1 and abs(height-size[1]) < 1, "wrong parity paper"
        assert not page.get_links(), "section probe leaked"
        if labels is None:
            image = page.get_pixmap(colorspace=pymupdf.csGRAY, annots=False)
            assert not page.get_text() and min(image.samples_mv) == 255, "printed on parity page"
            observed.append(dict(size=size,blank=True))
            continue
        # Adjacent text and fields can share a word (Title31). A visible
        # title must not mask a covered digit in that same PDF text run.
        glyphs = page.get_pixmap(matrix=pymupdf.Matrix(3,3), colorspace=pymupdf.csGRAY, annots=False)
        pixels = glyphs.samples_mv
        groups = [[],[],[]]
        extra = {}
        for block in page.get_text("rawdict")["blocks"]:
            for line in block.get("lines", []):
                for span in line["spans"]:
                    if bands:
                        # writerTabs brackets each gap with directional marks.
                        # Chromium can attach them to either neighboring word.
                        chars = [c for c in span["chars"] if c["c"] not in ("\u200e", "\u200f")]
                        if not chars:
                            continue
                        if len(chars) != len(span["chars"]):
                            rect = pymupdf.Rect(chars[0]["bbox"])
                            for char in chars[1:]:
                                rect |= char["bbox"]
                            span = dict(span, chars=chars, bbox=tuple(rect))
                    x,y,x1,y1 = span["bbox"]
                    assert 0 <= x < x1 <= width and 0 <= y < y1 <= height
                    region = 0 if y1 < 58 else 2 if y > height-58 else 1
                    text = "".join(c["c"] for c in span["chars"])
                    # Writer may insert a spacing glyph between Latin and CJK.
                    letters = text.strip() if libreoffice else text
                    mixed = bands and region == 0 and letters and set(letters) <= MIXED.keys()
                    if mixed:
                        for c in span["chars"]:
                            if c["c"].isspace():
                                continue
                            assert c["c"] not in extra
                            extra[c["c"]] = dict(span, bbox=c["bbox"])
                    elif bands and text in OUTER_TEXT:
                        assert text not in extra
                        extra[text] = span
                    else:
                        groups[region].append((x,x1,text))
                    if bands and region != 1:
                        key = ("top","bottom")[region//2]
                        if text not in OUTER_TEXT and not mixed:
                            extra.setdefault(key,[]).append(span)
                    for index, char in enumerate(span["chars"]):
                        if char["c"].isspace():
                            continue
                        x,y,x1,y1 = char["bbox"]
                        if x == x1:
                            # Writer maps "ft" in Fifth to one glyph with two
                            # Unicode characters. Its ink belongs to the f.
                            assert index and span["chars"][index-1]["c"] + char["c"] == "ft"
                            continue
                        left, right = round(3*x), round(3*x1)
                        assert any(min(pixels[j*glyphs.stride+left:j*glyphs.stride+right], default=255) < 150
                                   for j in range(round(3*y), round(3*y1))), "hidden running text"
        actual = tuple("".join(item[2] for item in sorted(group)) for group in groups)
        if libreoffice and fields and actual != labels:
            prefix = labels[0].split("-S")[0] + "-S"
            if actual[0] == prefix + ("!" if edited else "996!"):
                differences.add("missing_sectionpages" if edited else "cached_sectionpages")
                labels = (actual[0], *labels[1:])
        assert actual == labels, ("wrong PAGE or running text",number,actual,labels)
        for group, text in zip(groups[::2], labels[::2], strict=True):
            left = min(w[0] for w in group)
            right = max(w[1] for w in group)
            if fields or text.startswith(("Title","Intro")):
                assert abs((left+right-width)/2) < 4, "centered running text"
            elif text.startswith(("Even","Recto")):
                assert abs(width-right-42) < 3, "right-aligned footer"
            else:
                assert abs(left-42) < 3, "left-aligned running text"
        record = dict(size=size, header=actual[0], body=actual[1], footer=actual[2])
        if bands:
            record["bands"] = check_bands(extra, width, height, actual[0], libreoffice, differences)
            record["bands"]["bars_pt"] = [check_bar(glyphs, x, top, end, libreoffice, differences)
                                          for x, top, end in [(102,22,34), (162,400,410)]]
        observed.append(record)
    if differences & {"missing_sectionpages", "cached_sectionpages"}:
        assert all(s["header"].endswith("-S!" if edited else "-S996!") for s in observed if "header" in s)
    return dict(pages=len(pdf),sheets=observed,differences=sorted(differences),
                result="different" if differences else "matched")


def body_pages(pdf, libreoffice, expected, observed, differences):
    sheets = [page.get_text().splitlines() for page in pdf]
    if sheets == expected:
        differences = []
        for page, lines in zip(pdf, expected, strict=True):
            if not lines:
                assert min(page.get_pixmap().samples) == 255, "printed on parity page"
    else:
        assert libreoffice and sheets == observed, ("wrong PAGE or running text", sheets, expected)
    assert not any("writer.invalid/" in link.get("uri", "") for page in pdf for link in page.get_links()), "leaked field probe"
    return dict(pages=len(pdf), sheets=sheets, differences=differences,
                result="different" if differences else "matched")


def crossref_contents(pdf, edited, *, libreoffice=False):
    root = "1" if edited else "2"
    expected = [[f"Forward=Part {root}.a) below","Local=a) below",f"Part {root}. Main","a)","Leaf","Near=a) above"],
                [f"Full=Part {root}.a) above",f"Trim={root}.a)","Title=Leaf","Fourth"]]
    observed = [["Forward=below","Local=below",f"Part {root}. Main","a)","Leaf","Near=above"],
                ["Full=above",f"Trim=Part {root}.a)","Title=Leaf","Fourth"]]
    if not edited:
        expected.insert(0, ["Part 1. Intro"])
        observed.insert(0, ["Part 1. Intro"])
    return body_pages(pdf, libreoffice, expected, observed,
                      ["position_without_number","unsuppressed_number_prefix"])


def range_contents(pdf, edited, *, libreoffice=False):
    expected = [["Before=below","90","80","70","2","3","5","4","5","20","6","4","14"],
                ["After=above","Total=14","First=4","Row=10","Column=92","Cell=5","Fourth"]]
    if not edited:
        expected.insert(0, ["Intro"])
    observed = [
        ["Before=below","90","80","70","2","3","5","4","5","20","96","29.33","14"],
        ["After=above",*(name+"="+("" if edited else cache) for name,cache in
                          (("Total","997"),("First","996"),("Row","997"),("Column","996"),("Cell","997"))),"Fourth"]]
    if not edited:
        observed.insert(0, ["Intro"])
    return body_pages(pdf, libreoffice, expected, observed,
                      ["header_in_directional_aggregates",
                       "empty_qualified_formula" if edited else "cached_qualified_formula"])


def reference_contents(pdf, edited, *, libreoffice=False):
    header = "Short" if edited else "Long"
    expected = [[header,"Citrus","Forward=" + ("Other" if edited else "Three"),
                 "Name=Orange","12","Cell=High","Math=Double"],
                [header,"Citrus","Pages=" + ("2" if edited else "3"),"Fruit=Orange","Fourth"]]
    if not edited:
        expected.insert(0, [header,"Citrus","Intro"])
    observed = [
        ["Forward=Three","Name=Orange","12","Cell=","Math="],
        ["Pages=2","Fruit=Orange","Fourth"]
    ] if edited else [
        ["991","992","Intro"],
        ["991","992","Forward=Three","Name=Orange","12","Cell=997","Math=993"],
        ["991","992","Pages=3","Fruit=Orange","Fourth"]]
    differences = (["missing_running_conditions","missing_table_conditions","wrong_reference_branch"]
                   if edited else ["cached_running_conditions","cached_table_conditions"])
    return body_pages(pdf, libreoffice, expected, observed, differences)


def bookmark_contents(pdf, edited, *, libreoffice=False):
    expected = [["Forward=II", "Before=1", "Cell=2"],
                ["Later=3", "Back=2", "Value=4", "Repeat=3", "Fourth"]] if edited else [
        ["Intro=8"], ["Forward=X", "Before=9", "Cell=10"],
        ["Later=11", "Back=10", "Value=20", "Repeat=11", "Fourth"]]
    observed = [["Forward=", "Before=1", "Cell=2"],
                ["Later=3", "Back=", "Value=", "Repeat=3", "Fourth"]] if edited else [
        ["Intro=8"], ["Forward=997", "Before=9", "Cell=10"],
        ["Later=11", "Back=996", "Value=996993", "Repeat=11", "Fourth"]]
    return body_pages(pdf, libreoffice, expected, observed, [
        "empty_bookmark_results" if edited else "cached_bookmark_results"])


def running_contents(pdf, edited, *, libreoffice=False):
    expected = [
        ("HII/08-2", "Pair=1/2", "F4"),
        ("HII/09-2", "Third", "F4"),
        ("HIII/01-3", "FourthNext3", "F6"),
        ("HIV/02-4", "Tail=4", "F8"),
    ] if edited else [
        ("HIV/08-4", "Intro=4", "F8"),
        ("HVI/09-6", "Pair=5/6", "F12"),
        ("HVI/10-6", "Third", "F12"),
        None,
        ("HVII/01-7", "FourthNext7", "F14"),
        ("HVIII/02-8", "Tail=8", "F16"),
    ]
    if libreoffice:
        observed = [
            ("HII/8", "Pair=1/2", "F2"),
            ("HII/9", "Third", "F2"),
            ("HXII/1", "Fourth312", "F12"),
            ("HXIII/2", "Tail=13", "F13"),
        ] if edited else [
            ("HIV/8", "Intro=4", "F4993"),
            ("HIV/9", "Pair=5/6", "F4993"),
            ("HIV/10", "Third", "F4993"),
            ("HXII/1", "Fourth712991", "F12993"),
            ("HXIII/2", "Tail=13", "F13993"),
        ]
        if [p.get_text().splitlines() for p in pdf] == [[h, f, b] for h, b, f in observed]:
            result = check_pages(pdf, observed, edited, fields=True)
            differences = ["missing_picture", "missing_arithmetic", "both_branch_values", "wrong_sequence"]
            if not edited:
                differences += ["missing_parity", "stale_reference", "cached_condition", "cached_arithmetic"]
            return dict(result, differences=differences, result="different")
    return check_pages(pdf, expected, edited, fields=True)


def location_contents(pdf, edited, *, libreoffice=False):
    expected = ([["Here=VII", "Cell=71", "Span=1"], []] if edited else
                [["First"], ["Here=VIII", "Cell=82", "Span=2"]])
    expected += [["Start=21", "Fourth", "Check=Early"], ["End=28"]]
    observed = ([["Here=VII", "Cell=7** Expression is faulty **", "Span="],
                 ["Start=21", "Fourth", "Check="], ["End=224"]] if edited else
                [["First"], ["Here=VIII", "Cell=8996** Expression is faulty **", "Span=996"],
                 ["Start=21", "Fourth", "Check=991"], ["End=229964992"]])
    differences = ["invalid_table_formula", "leaked_operands"]
    differences += (["missing_parity", "missing_section_count", "missing_condition"] if edited else
                    ["cached_section_count", "cached_condition", "cached_arithmetic"])
    return body_pages(pdf, libreoffice, expected, observed, differences)


def branch_contents(pdf, edited, *, libreoffice=False):
    expected = ([["Base=7", "Pick=Reset20", "Repeat=20"], ["Value=6@20", "Tail=21", "Fourth"]] if edited else
                [["First"], ["Base=7", "Pick=Next8", "Repeat=8"], ["Value=6@8", "Tail=9", "Fourth"]])
    observed = ([["Base=7", "Pick=820", "Repeat=20"], ["Value=", "Tail=21", "Fourth"]] if edited else
                [["First"], ["Base=7", "Pick=820991", "Repeat=20"], ["Value=997", "Tail=21", "Fourth"]])
    differences = ["both_branch_values", "missing_arithmetic"] if edited else [
        "both_branch_values", "cached_condition", "wrong_sequence", "cached_arithmetic"]
    return body_pages(pdf, libreoffice, expected, observed, differences)


def nested_contents(pdf, edited, *, libreoffice=False):
    expected = ([["Result=006", "Repeat=1"], ["Branch=Short", "Fourth"]] if edited else
                [["Intro=9"], ["Result=026", "Repeat=10"], ["Branch=Long", "Fourth"]])
    observed = ([["Result=21", "Repeat=1"], ["Branch=2Long", "Fourth"]] if edited else
                [["Intro=9"], ["Result=310994993", "Repeat=10"], ["Branch=3Long", "Fourth"]])
    differences = ["leaked_operands", "missing_number_format", "missing_arithmetic",
                   "wrong_condition" if edited else "cached_arithmetic"]
    return body_pages(pdf, libreoffice, expected, observed, differences)


def sequence_contents(pdf, edited, *, libreoffice=False):
    expected = ([["Next=I", "Cell=2"], ["Ref=02 Fig 2", "Value=6@2", "Fourth"]] if edited else
                [["Intro=9"], ["Next=X", "Cell=11"], ["Ref=03 Fig 11", "Value=6@11", "Fourth"]])
    observed = expected[:-1] + [["Ref=2" if edited else "Ref=3", "Value=" if edited else "Value=996", "Fourth"]]
    differences = ["missing_number_format", "missing_sequence_reference",
                   "missing_arithmetic" if edited else "cached_arithmetic"]
    return body_pages(pdf, libreoffice, expected, observed, differences)


# Pair each verifier with the single-field mutations it has to reject.
FIELD_CASES = {
    "folio-crossrefs": (crossref_contents, [
        ("crossref-number",0,"Forward=Part 1.a) below","Forward=Part 2.a) below"),
        ("crossref-position",0,"Local=a) below","Local=a) above"),
        ("crossref-relative",0,"Near=a) above","Near=1.a) above"),
        ("crossref-full",1,"Full=Part 1.a) above","Full=Part 2.a) above"),
        ("crossref-literal",1,"Trim=1.a)","Trim=9.a)"),
    ]),
    "folio-ranges": (range_contents, [
        ("range-before",0,"Before=below","Before=above"),
        ("range-result",0,"14","99"),
        ("range-after",1,"After=above","After=below"),
        ("range-sum",1,"Total=14","Total=13"),
        ("range-scalar",1,"First=4","First=9"),
        ("range-axis-row",1,"Row=10","Row=11"),
        ("range-axis-column",1,"Column=92","Column=5"),
        ("range-axis-cell",1,"Cell=5","Cell=92"),
    ]),
    "folio-references": (reference_contents, [
        ("reference-cache", 0, "Forward=Other", "Forward=Three"),
        ("reference-operand", 0, "Cell=High", "Cell=Low"),
        ("reference-math", 0, "Math=Double", "Math=Stale"),
        ("reference-band", 1, "Short", "Long"),
        ("reference-ref", 1, "Citrus", "Other"),
    ]),
    "folio-bookmark": (bookmark_contents, [
        ("bookmark-cache", 0, "Forward=II", "Forward=X"),
        ("bookmark-target", 0, "Cell=2", "Cell=10"),
        ("bookmark-current", 1, "Back=2", "Back=3"),
        ("bookmark-nested", 1, "Value=4", "Value=6"),
        ("bookmark-advanced", 1, "Repeat=3", "Repeat=5"),
    ]),
    "folio-running": (running_contents, [
        ("running-first-write", 0, "HII/08-2", "HI/08-1"),
        ("running-future-write", 1, "HII/09-2", "HIII/09-3"),
        ("running-logical-page", 2, "HIII/01-3", "HII/01-2"),
        ("running-both-branches", 2, "F6", "F24"),
        ("running-advanced-body", 3, "Tail=4", "Tail=7"),
    ]),
    "folio-locations": (location_contents, [
        ("location-stale-page", 0, "Here=VII", "Here=VIII"),
        ("location-stale-table", 0, "Cell=71", "Cell=82"),
        ("location-stale-span", 0, "Span=1", "Span=2"),
        ("location-physical-page", 2, "Start=21", "Start=3"),
        ("location-wrong-branch", 2, "Check=Early", "Check=Late"),
        ("location-before-wrap", 3, "End=28", "End=27"),
    ]),
    "folio-branch": (branch_contents, [
        ("branch-prior-result", 0, "Pick=Reset20", "Pick=Next8"),
        ("branch-dead-write", 0, "Repeat=20", "Repeat=8"),
        ("branch-stale-picture", 1, "Value=6@20", "Value=6@7"),
        ("branch-replayed", 1, "Tail=21", "Tail=22"),
    ]),
    "folio-nested": (nested_contents, [
        ("nested-stale-pages", 0, "Result=006", "Result=008"),
        ("nested-cached-child", 0, "Result=006", "Result=994"),
        ("nested-sequence-replayed", 0, "Repeat=1", "Repeat=2"),
        ("nested-wrong-branch", 1, "Branch=Short", "Branch=Long"),
    ]),
    "folio-sequences": (sequence_contents, [
        ("stale-sequence-start", 0, "Next=I", "Next=X"),
        ("missed-table-sequence", 0, "Cell=2", "Cell=1"),
        ("stale-sequence-page-count", 1, "Ref=02", "Ref=03"),
        ("stale-sequence-reference", 1, "Fig 2", "Fig 11"),
        ("stale-formula-reference", 1, "6@2", "6@1"),
    ]),
    "folio-fallback": (regional_contents, [
        ("fallback-radix", 0, "H1.235,25", "H1.235.25"),
        ("fallback-branch", 1, "Early", "Late"),
        ("fallback-total", 2, "04,0", "05,0"),
    ]),
    "folio-regional": (regional_contents, [
        ("regional-radix", 0, "H1.235,25", "H1.235.25"),
        ("regional-grouping", 1, "H1.236,25", "H1236,25"),
        ("regional-comparison", 2, "Late", "Early"),
        ("regional-total", 3, "04,0", "05,0"),
    ]),
    "folio-decimals": (decimal_contents, [
        ("wrong-negative-branch", 0, "D(0.50)", "D+0.50"),
        ("stale-decimal-divisor", 1, "R0.50", "R0.40"),
        ("wrong-zero-branch", 2, "Dzero", "D0.00"),
        ("wrong-tie-rounding", 3, "/0.3", "/0.2"),
        ("dropped-positive-sign", 3, "D+0.25", "D0.25"),
    ]),
    "folio-arithmetic": (arithmetic_contents, [
        ("wrong-modulo-parity", 0, "[Odd-1]", "[Even-1]"),
        ("wrong-remaining-count", 1, "More-02", "More-03"),
        ("premature-formula-end", 2, "More-01", "End"),
        ("wrong-section-product", 3, "End/04", "End/06"),
    ]),
    "folio-conditional": (conditional_contents, [
        ("cached-outer-if", 0, "[A&B-4]", "[991]"),
        ("premature-last-page", 2, "[Mid-3/4]", "[Last-3]"),
        ("missed-last-page", 3, "[Last-4]", "[Mid-4/4]"),
        ("prior-section-branch", 1, "Short-2/2", "Long-3/2"),
    ]),
    "folio-pictures": (picture_contents, [
        ("missing-page-padding", 0, "009", "9"),
        ("changed-picture-text", 1, "A&B", "AB"),
        ("lost-picture-space", 2, "of 04", "of04"),
        ("wrong-picture-total", 2, "04-", "05-"),
        ("wrong-picture-section", 3, "S02!", "S03!"),
        ("dropped-decimals", 3, "12.00", "12"),
    ]),
    "folio-fields": (field_contents, [
        ("wrong-logical-page", 2, "P[5]", "P[6]"),
        ("wrong-total-pages", 0, "/4-", "/5-"),
        ("wrong-section-pages", 1, "S2!", "S3!"),
        ("wrong-field-switch", 3, "+vi.", "+VI."),
    ]),
}


def field_controls(data, case):
    verify, mutations = FIELD_CASES[case]

    def rejected(pdf, label, reason):
        try:
            verify(pdf, True)
        except AssertionError as error:
            assert reason in str(error), (label, error)
            return label
        raise AssertionError("Missed "+label)

    if case == "folio-locations":
        for label, reason in (("location-blank-ink", "printed on parity page"),
                              ("location-probe", "leaked field probe")):
            with pymupdf.open(stream=data, filetype="pdf") as pdf:
                box = pymupdf.Rect(60, 70, 68, 78)
                if label == "location-blank-ink":
                    pdf[1].draw_rect(box, fill=(0,0,0))
                else:
                    pdf[0].insert_link({"kind":pymupdf.LINK_URI, "from":box,
                                        "uri":"https://writer.invalid/run/source/2"})
                damaged = pdf.tobytes()
            with pymupdf.open(stream=damaged, filetype="pdf") as pdf:
                yield rejected(pdf, label, reason)
    for label, page_index, old, new in mutations:
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            page = pdf[page_index]
            rect, = page.search_for(old)
            page.add_redact_annot(rect, text=new, fontsize=7)
            page.apply_redactions()
            damaged = pdf.tobytes()
        with pymupdf.open(stream=damaged,filetype="pdf") as pdf:
            assert new in pdf[page_index].get_text(), label
            yield rejected(pdf, label, "wrong PAGE or running text")


def controls(data):
    for label, reason in (("removed-parity-sheet","missing parity page"),
                          ("ink-on-parity-sheet","printed on parity page"),
                          ("wrong-parity-paper","wrong parity paper"),
                          ("covered-page-field","hidden running text"),
                          ("stale-section-page","wrong PAGE or running text")):
        with pymupdf.open(stream=data, filetype="pdf") as pdf:
            if label == "removed-parity-sheet":
                pdf.delete_page(1)
            elif label == "ink-on-parity-sheet":
                pdf[4].draw_rect((42,20,53,22),fill=(0,0,0))
            elif label == "wrong-parity-paper":
                pdf[1].set_mediabox((0,0,360,432))
            elif label == "covered-page-field":
                page = pdf[2]
                box, = page.search_for("31")
                page.draw_rect(box + (-1,-1,1,1),color=None,fill=(1,1,1))
            else:
                pdf[6].insert_text((150,32),"999",fontsize=9)
            damaged = pdf.tobytes()
        with pymupdf.open(stream=damaged,filetype="pdf") as pdf:
            try:
                contents(pdf, True)
            except AssertionError as error:
                assert reason in str(error), (label, error)
                yield label
            else:
                raise AssertionError("Missed "+label)
