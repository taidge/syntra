"""Hand-authored ECMA-376 standard parts; never invokes syntra exporters.

Run from any cwd with Python's standard library. Fixtures intentionally contain
both representable features and explicit unsupported features. No customXml.
"""
from pathlib import Path
from io import BytesIO
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED
import base64

HERE = Path(__file__).parent
S = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
A = 'http://schemas.openxmlformats.org/drawingml/2006/main'
P = 'http://schemas.openxmlformats.org/presentationml/2006/main'
C = 'http://schemas.openxmlformats.org/drawingml/2006/chart'
R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'

def rels(*items):
    return '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' + ''.join(
        f'<Relationship Id="{key}" Type="{R}/{kind}" Target="{target}"' + (' TargetMode="External"' if external else '') + '/>'
        for key,kind,target,external in items) + '</Relationships>'

TREE = ('<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/>'
        '<p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>')
COLOR_MAP = ('<p:clrMap accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" '
             'bg1="lt1" bg2="lt2" tx1="dk1" tx2="dk2" hlink="hlink" folHlink="folHlink"/>')
FILL = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
LINES = ''.join(f'<a:ln w="{width}">{FILL}</a:ln>' for width in (9525, 19050, 28575))
FONT_SCRIPTS = '<a:ea typeface=""/><a:cs typeface=""/>'

THEME = f'''<a:theme xmlns:a="{A}" name="Independent"><a:themeElements><a:clrScheme name="Independent">
<a:dk1><a:sysClr val="windowText" lastClr="112233"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>
<a:dk2><a:srgbClr val="222222"/></a:dk2><a:lt2><a:srgbClr val="EEEEEE"/></a:lt2>
<a:accent1><a:srgbClr val="336699"/></a:accent1><a:accent2><a:srgbClr val="CC5500"/></a:accent2>
<a:accent3><a:srgbClr val="55AA55"/></a:accent3><a:accent4><a:srgbClr val="AA55AA"/></a:accent4>
<a:accent5><a:srgbClr val="55AAAA"/></a:accent5><a:accent6><a:srgbClr val="AAAA55"/></a:accent6>
<a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink>
</a:clrScheme><a:fontScheme name="Independent"><a:majorFont><a:latin typeface="Georgia"/>{FONT_SCRIPTS}</a:majorFont>
<a:minorFont><a:latin typeface="Calibri"/>{FONT_SCRIPTS}</a:minorFont></a:fontScheme>
<a:fmtScheme name="Independent">
<a:fillStyleLst>{FILL*3}</a:fillStyleLst><a:lnStyleLst>{LINES}</a:lnStyleLst>
<a:effectStyleLst>{'<a:effectStyle><a:effectLst/></a:effectStyle>'*3}</a:effectStyleLst>
<a:bgFillStyleLst>{FILL*3}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>'''

CHART = f'''<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Regional sales</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Sales</c:v></c:tx><c:spPr><a:solidFill><a:srgbClr val="336699"/></a:solidFill></c:spPr><c:cat><c:strRef><c:f>'Data'!$A$2:$A$4</c:f><c:strCache><c:ptCount val="3"/><c:pt idx="0"><c:v>East</c:v></c:pt><c:pt idx="1"><c:v>West</c:v></c:pt><c:pt idx="2"><c:v>East</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>'Data'!$B$2:$B$4</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="3"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt><c:pt idx="2"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea></c:chart></c:chartSpace>'''

def print_settings():
    """The only numeric inputs are outside the print area or hidden."""
    def text(address, value):
        return f'<c r="{address}" t="inlineStr"><is><t>{value}</t></is></c>'

    rows = []
    for n in range(1, 94):
        label = {1: 'REPEAT', 2: 'OUTSIDE', 93: 'AFTER'}.get(n, f'ID{n - 2:03d}')
        attrs = ' hidden="1" ht="24" customHeight="1"' if n == 4 else ''
        cells = '<c r="A2"><v>7000</v></c>' if n == 2 else ''
        cells += text(f'B{n}', label)
        if n == 4:
            cells += '<c r="C4"><v>123</v></c>'
        if n == 6:
            cells += text('C6', 'HIDDEN_COL')
        if n == 92:
            cells += text('D92', 'LAST')
        if n == 91:
            cells += '<c r="D91"><f>A2+C4</f><v>-1</v></c>'
        rows.append(f'<row r="{n}"{attrs}>{cells}</row>')
    owner = "'O''Brien, FY'!"
    parts = {
        '[Content_Types].xml': '''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>''',
        '_rels/.rels': rels(('rId1','officeDocument','xl/workbook.xml',False)),
        'xl/_rels/workbook.xml.rels': rels(*[(f'rId{i}','worksheet',f'worksheets/sheet{i}.xml',False) for i in (1,2)]),
        'xl/workbook.xml': f'''<workbook xmlns="{S}" xmlns:r="{R}">
<sheets><sheet name="O'Brien, FY" sheetId="1" r:id="rId1"/><sheet name="Other" sheetId="2" r:id="rId2"/></sheets>
<definedNames>
<definedName name="_xlnm.Print_Area" localSheetId="0">{owner}$B$3:$D$92</definedName>
<definedName name="_xlnm.Print_Titles" localSheetId="0">{owner}$A:$A,{owner}$1:$1</definedName>
</definedNames></workbook>''',
        'xl/worksheets/sheet1.xml': f'''<worksheet xmlns="{S}">
<sheetFormatPr defaultRowHeight="18"/>
<cols><col min="3" max="3" width="15" customWidth="1" hidden="1"/></cols>
<sheetData>{''.join(rows)}</sheetData></worksheet>''',
        'xl/worksheets/sheet2.xml': f'<worksheet xmlns="{S}"><sheetData><row r="1">{text("A1","EXCLUDED")}</row></sheetData></worksheet>',
    }
    for name in ('print-settings.xlsx', 'print-default.xlsx'):
        if name == 'print-default.xlsx':
            key = 'xl/worksheets/sheet1.xml'
            parts[key] = parts[key].replace('<sheetFormatPr defaultRowHeight="18"/>', '')
        write_fixture(name, parts)


def write_fixture(name, parts):
    (HERE / name).write_bytes(fixture_bytes(parts))


def fixture_bytes(parts):
    stream = BytesIO()
    with ZipFile(stream, 'w') as output:
        for path, data in sorted(parts.items()):
            output.writestr(ZipInfo(path), data, compress_type=ZIP_DEFLATED)
    return stream.getvalue()


def worksheet_parts(entries, definitions, count, views=''):
    types = ''.join(f'<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' for i in range(1, count + 1))
    return {
        '[Content_Types].xml': f'''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
{types}</Types>''',
        '_rels/.rels': rels(('rId1','officeDocument','xl/workbook.xml',False)),
        'xl/_rels/workbook.xml.rels': rels(*[(f'rId{i}','worksheet',f'worksheets/sheet{i}.xml',False) for i in range(1, count + 1)]),
        'xl/workbook.xml': f'''<workbook xmlns="{S}" xmlns:r="{R}">{views}<sheets>{entries}</sheets>
{definitions}</workbook>''',
    }


def filtered_pivots():
    # The cache is shared, and the Channel item order deliberately differs
    # from both the cache dictionary and the first row in the worksheet.
    headers = ('Region', 'Amount', 'Channel', 'State')
    rows = [
        ('West', 20, 'Web', 'Open'), ('East', 10, 'Web', 'Open'),
        ('East', 14, 'Web', 'Paid'), ('East', 200, 'Shop', 'Open'),
        ('West', 400, 'Web', 'Void'), ('Other', 800, 'Shop', 'Paid'),
        ('East', 'note', 'Web', 'Open'), ('West', None, 'Web', 'Paid'),
    ]
    results = {'Sum': (24, 20), 'Count': (3, 1), 'Average': (12, 20)}
    names = ['Data', *results]
    sheets = ''.join(f'<sheet name="{name}" sheetId="{i}" r:id="rId{i}"/>' for i, name in enumerate(names, 1))
    parts = worksheet_parts(sheets, '<pivotCaches><pivotCache cacheId="1" r:id="cache"/></pivotCaches>', len(names))
    cache = 'pivotCache/pivotCacheDefinition1.xml'
    parts['xl/_rels/workbook.xml.rels'] = rels(
        *((f'rId{i}', 'worksheet', f'worksheets/sheet{i}.xml', False) for i in range(1, 5)),
        ('cache', 'pivotCacheDefinition', cache, False))

    def part(path, kind, xml):
        entry = f'<Override PartName="/xl/{path}" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.{kind}+xml"/>'
        parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>', entry + '</Types>')
        parts['xl/' + path] = xml

    def sheet(data):
        body = ''
        for r, row in enumerate(data, 1):
            cells = ''
            for col, value in zip('ABCD', row):
                if isinstance(value, str):
                    cells += f'<c r="{col}{r}" t="inlineStr"><is><t>{value}</t></is></c>'
                elif value is not None:
                    cells += f'<c r="{col}{r}"><v>{value}</v></c>'
            body += f'<row r="{r}">{cells}</row>'
        return f'<worksheet xmlns="{S}"><sheetData>{body}</sheetData></worksheet>'

    parts['xl/worksheets/sheet1.xml'] = sheet([headers, *rows])
    fields, records = '', ''
    columns = [list(dict.fromkeys(col)) for col in zip(*rows)]
    for name, column in zip(headers, columns):
        flags = ' containsNumber="1" containsMixedTypes="1" containsBlank="1"' if name == 'Amount' else ''
        items = ''.join('<m/>' if v is None else f'<n v="{v}"/>' if isinstance(v, int) else f'<s v="{v}"/>' for v in column)
        fields += f'<cacheField name="{name}"><sharedItems count="{len(column)}"{flags}>{items}</sharedItems></cacheField>'
    for row in rows:
        records += '<r>' + ''.join(f'<x v="{col.index(v)}"/>' for col, v in zip(columns, row)) + '</r>'
    part(cache, 'pivotCacheDefinition', f"""<pivotCacheDefinition xmlns="{S}" xmlns:r="{R}" r:id="records" recordCount="8">
<cacheSource type="worksheet"><worksheetSource sheet="Data" ref="A1:D9"/></cacheSource>
<cacheFields count="4">{fields}</cacheFields></pivotCacheDefinition>""")
    parts['xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels'] = rels(('records','pivotCacheRecords','pivotCacheRecords1.xml',False))
    part('pivotCache/pivotCacheRecords1.xml','pivotCacheRecords',f'<pivotCacheRecords xmlns="{S}" count="8">{records}</pivotCacheRecords>')
    for i, (name, (east, west)) in enumerate(results.items(), 1):
        parts[f'xl/worksheets/sheet{i+1}.xml'] = sheet([
            ('Channel','Web'),('State','(Multiple Items)'),(),('Region',name + ' of Amount'),('East',east),('West',west)])
        pivot = f'pivotTables/pivotTable{i}.xml'
        parts[f'xl/worksheets/_rels/sheet{i+1}.xml.rels'] = rels(('pivot','pivotTable','../' + pivot,False))
        parts[f'xl/pivotTables/_rels/pivotTable{i}.xml.rels'] = rels(('cache','pivotCacheDefinition','../' + cache,False))
        part(pivot, 'pivotTable', f"""<pivotTableDefinition xmlns="{S}" name="{name}Report" dataCaption="Values" cacheId="1" rowGrandTotals="0" colGrandTotals="0">
<location ref="A4:B6" firstHeaderRow="0" firstDataRow="1" firstDataCol="1" rowPageCount="2" colPageCount="1"/>
<pivotFields count="4">
<pivotField axis="axisRow" showAll="0"><items count="3"><item x="1"/><item x="0"/><item x="2"/></items></pivotField>
<pivotField dataField="1"/>
<pivotField axis="axisPage"><items count="2"><item x="1"/><item x="0"/></items></pivotField>
<pivotField axis="axisPage" multipleItemSelectionAllowed="1"><items count="3"><item x="2" h="1"/><item x="1"/><item x="0"/></items></pivotField>
</pivotFields><rowFields count="1"><field x="0"/></rowFields><rowItems count="2"><i><x v="0"/></i><i><x v="1"/></i></rowItems>
<pageFields count="2"><pageField fld="2" item="1" hier="-1"/><pageField fld="3" hier="-1"/></pageFields>
<dataFields count="1"><dataField name="{name} of Amount" fld="1" subtotal="{name.lower()}"/></dataFields></pivotTableDefinition>""")
    write_fixture('report-pivots.xlsx', parts)


def drawing_areas():
    import struct
    import zlib

    parts = worksheet_parts('<sheet name="Data" sheetId="1" r:id="rId1"/>', """<definedNames>
<definedName name="_xlnm.Print_Area" localSheetId="0">'Data'!$C$4:$E$35,'Data'!$G$40:$I$43</definedName>
<definedName name="_xlnm.Print_Titles" localSheetId="0">'Data'!$A:$A,'Data'!$1:$1</definedName>
</definedNames>""", 1)
    parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>', """
<Default Extension="png" ContentType="image/png"/>
<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>
<Override PartName="/xl/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
</Types>""")
    rows = []
    for row, cells in [(1, [('C','FIRST'),('G','SECOND')]), (2,[('A','East'),('B',10)]),
                       (3,[('A','West'),('B',20)]), (4,[('A','East'),('B',5)]),
                       (12,[('D','START')]), (32,[('C','END')]), (37,[('F','OMITTED')]), (41,[('A','LAST')])]:
        data = ''.join(f'<c r="{c}{row}"><v>{v}</v></c>' if isinstance(v,int) else
                       f'<c r="{c}{row}" t="inlineStr"><is><t>{v}</t></is></c>' for c,v in cells)
        rows.append(f'<row r="{row}">{data}</row>')
    parts['xl/worksheets/sheet1.xml'] = f"""<worksheet xmlns="{S}" xmlns:r="{R}">
<sheetFormatPr defaultRowHeight="18"/><cols><col min="1" max="9" width="12" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData><drawing r:id="dr"/></worksheet>"""
    parts['xl/worksheets/_rels/sheet1.xml.rels'] = rels(('dr','drawing','../drawings/drawing1.xml',False))
    parts['xl/charts/chart1.xml'] = CHART
    links = [('ch','chart','../charts/chart1.xml',False)]

    def chunk(key, data):
        return struct.pack('>I',len(data)) + key + data + struct.pack('>I',zlib.crc32(key+data))

    def anchor(col, row, dx, dy, w, h, obj):
        return f"""<xdr:oneCellAnchor><xdr:from><xdr:col>{col}</xdr:col><xdr:colOff>{dx*9525}</xdr:colOff>
<xdr:row>{row}</xdr:row><xdr:rowOff>{dy*9525}</xdr:rowOff></xdr:from>
<xdr:ext cx="{w*9525}" cy="{h*9525}"/>{obj}<xdr:clientData/></xdr:oneCellAnchor>"""

    anchors = []
    for i,(label,rgb,box) in enumerate([
        ('corner','00C000',(0,0,4,4,18,14)), ('omitted','FF8000',(1,1,5,4,32,12)),
        ('enter','FF0000',(1,2,64,12,60,36)), ('leave','0000FF',(4,6,64,0,60,32)),
        ('pagebreak','FF00FF',(3,30,10,0,40,64)), ('second','00CCCC',(8,41,42,0,54,36)),
    ],1):
        name = f'xl/media/{label}.png'
        parts[name] = (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR',struct.pack('>IIBBBBB',1,1,8,2,0,0,0)) +
                       chunk(b'IDAT',zlib.compress(b'\0'+bytes.fromhex(rgb))) + chunk(b'IEND',b''))
        links.append((label,'image','../media/'+label+'.png',False))
        obj = f"""<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="{i}" name="{label}"/><xdr:cNvPicPr/></xdr:nvPicPr>
<xdr:blipFill><a:blip r:embed="{label}"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>
<xdr:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>"""
        anchors.append(anchor(*box,obj))
    anchors.append(anchor(5,39,64,0,210,94,f"""<xdr:graphicFrame><xdr:nvGraphicFramePr>
<xdr:cNvPr id="7" name="Chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
<xdr:xfrm/><a:graphic><a:graphicData uri="{C}"><c:chart r:id="ch"/></a:graphicData></a:graphic></xdr:graphicFrame>"""))
    parts['xl/drawings/drawing1.xml'] = f"""<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="{A}" xmlns:c="{C}" xmlns:r="{R}">{''.join(anchors)}</xdr:wsDr>"""
    parts['xl/drawings/_rels/drawing1.xml.rels'] = rels(*links)
    write_fixture('drawing-areas.xlsx', parts)


def drawing_workbook():
    """Source sheets follow their drawing owner. Names, values and labels have independent links."""
    entries = ''.join(f'<sheet name="{name}" sheetId="{i}" r:id="rId{i}"/>'
                      for i,name in enumerate(["Report","Q1's Data","Places"],1))
    parts = worksheet_parts(entries, "", 3)
    parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>', """
<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>
<Override PartName="/xl/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
</Types>""")
    parts['xl/worksheets/sheet1.xml'] = f'<worksheet xmlns="{S}" xmlns:r="{R}"><sheetData/><drawing r:id="dr"/></worksheet>'
    parts['xl/worksheets/_rels/sheet1.xml.rels'] = rels(('dr','drawing','../drawings/drawing1.xml',False))
    parts['xl/drawings/_rels/drawing1.xml.rels'] = rels(('ch','chart','../charts/chart1.xml',False))
    parts['xl/drawings/drawing1.xml'] = f"""<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="{A}" xmlns:c="{C}" xmlns:r="{R}">
<xdr:oneCellAnchor><xdr:from><xdr:col>1</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
<xdr:ext cx="4762500" cy="2857500"/><xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="7" name="Chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
<xdr:xfrm/><a:graphic><a:graphicData uri="{C}"><c:chart r:id="ch"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:oneCellAnchor></xdr:wsDr>"""
    return parts


def series_reference(kind, address, values):
    points = ''.join(f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i,v in enumerate(values))
    return f'<c:{kind}Ref><c:f>{address}</c:f><c:{kind}Cache><c:ptCount val="{len(values)}"/>{points}</c:{kind}Cache></c:{kind}Ref>'


def linked_series():
    parts = drawing_workbook()
    def text(cell, value):
        return f'<c r="{cell}" t="inlineStr"><is><t>{value}</t></is></c>'
    labels = ["East","West","South"]
    series = [("B","Sales",[10,20,5]), ("C","Returns",[1,2,3])]
    rows = '<row r="1">'+''.join(text(col+"1", name) for col,name,_ in series)+'</row>'
    for i in range(3):
        rows += f'<row r="{i+2}">'+''.join(f'<c r="{col}{i+2}"><v>{vals[i]}</v></c>' for col,_,vals in series)+'</row>'
    parts['xl/worksheets/sheet2.xml'] = f'<worksheet xmlns="{S}"><sheetData>{rows}</sheetData></worksheet>'
    rows = ''.join(f'<row r="{i}">{text("A"+str(i),label)}</row>' for i,label in enumerate(labels,2))
    parts['xl/worksheets/sheet3.xml'] = f'<worksheet xmlns="{S}"><sheetData>{rows}</sheetData></worksheet>'
    body = ""
    for i,(col,name,vals) in enumerate(series):
        base = f"'Q1''s Data'!${col}"
        tx = series_reference("str",base+"$1",[name])
        cat = series_reference("str","'Places'!$A$2:$A$4",labels)
        val = series_reference("num",base+"$2:$"+col+"$4",vals)
        body += f'<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx>{tx}</c:tx><c:cat>{cat}</c:cat><c:val>{val}</c:val></c:ser>'
    parts['xl/charts/chart1.xml'] = CHART.split("<c:ser>")[0] + body + CHART.split("</c:ser>")[1]
    plot = parts['xl/charts/chart1.xml']
    plot = plot.replace('<c:axId val="1"/>','<c:dLbls><c:showVal val="1"/></c:dLbls><c:axId val="1"/>',1)
    parts['xl/charts/chart1.xml'] = plot.replace('</c:plotArea>','</c:plotArea><c:legend><c:legendPos val="b"/></c:legend>')
    write_fixture('linked-series.xlsx', parts)
    # Same data, with a worksheet name shadowing the global one. The scope
    # of DisplayName and the sheet containing its header are different.
    names = """<definedNames>
<definedName name="DisplayName" localSheetId="0">'Q1''s Data'!$B$1</definedName>
<definedName name="Regions">'Places'!$A$2:$A$4</definedName>
<definedName name="Amounts">'Q1''s Data'!$B$2:$B$4</definedName>
<definedName name="Amounts" localSheetId="1">'Q1''s Data'!$C$2:$C$4</definedName>
</definedNames>"""
    parts["xl/workbook.xml"] = parts["xl/workbook.xml"].replace("</sheets>","</sheets>"+names)
    plot = parts["xl/charts/chart1.xml"]
    for ref, key in [("'Q1''s Data'!$B$1","Report!DisplayName"), ("'Places'!$A$2:$A$4","Regions"),
                     ("'Q1''s Data'!$B$2:$B$4","[0]!Amounts"), ("'Q1''s Data'!$C$2:$C$4","'Q1''s Data'!Amounts")]:
        assert ref in plot
        plot = plot.replace(ref,key)
    parts["xl/charts/chart1.xml"] = plot
    write_fixture("named-series.xlsx",parts)
    # Isolate sheet order from export. Do not regenerate the chart or its cache.
    import re
    xml = parts["xl/workbook.xml"]
    tabs = re.findall(r"<sheet [^>]+/>",xml)
    report, data, places = tabs
    parts["xl/workbook.xml"] = xml.replace("".join(tabs),report+places+data).replace(
        'localSheetId="1"', 'localSheetId="2"')
    write_fixture("named-series-last.xlsx",parts)

    # Two live values and three noncontiguous returns. Leave the original
    # caches in place and put decoys in both gaps.
    parts["xl/workbook.xml"] = (xml
        .replace("'Places'!$A$2:$A$4", "Places!$A$2:$A$3,Places!$A$7")
        .replace("'Q1''s Data'!$B$2:$B$4", "OFFSET('Q1''s Data'!$B$2,0,0,COUNT('Q1''s Data'!$B$2:$B$8),1)")
        .replace("'Q1''s Data'!$C$2:$C$4", "('Q1''s Data'!$C$2:$C$3,'Q1''s Data'!$C$7)"))
    parts["xl/worksheets/sheet2.xml"] = (parts["xl/worksheets/sheet2.xml"]
        .replace('<c r="B4"><v>5</v></c>', '').replace('<v>3</v>', '<v>96</v>')
        .replace('</sheetData>', '<row r="7"><c r="C7"><v>3</v></c></row></sheetData>'))
    parts["xl/worksheets/sheet3.xml"] = (parts["xl/worksheets/sheet3.xml"]
        .replace('South','Skipped').replace('</sheetData>', '<row r="7">'+text("A7","South")+'</row></sheetData>'))
    write_fixture("dynamic-series.xlsx",parts)

    # Move the last category and value to the opposite tab. The INDEX
    # endpoint depends on markers on Places, independent of the plotted data.
    parts["xl/workbook.xml"] = (parts["xl/workbook.xml"]
        .replace("Places!$A$7", "'Q1''s Data'!$E$7")
        .replace("'Q1''s Data'!$C$7", "Places!$C$7")
        .replace("OFFSET('Q1''s Data'!$B$2,0,0,COUNT('Q1''s Data'!$B$2:$B$8),1)",
                 "'Q1''s Data'!$B$2:INDEX('Q1''s Data'!$B$2:$B$8,COUNT(Places!$B$2:$B$8))"))
    parts["xl/worksheets/sheet2.xml"] = parts["xl/worksheets/sheet2.xml"].replace(
        '<c r="C7"><v>3</v></c>', '<c r="C7"><v>48</v></c>'+text("E7","South"))
    markers = parts["xl/worksheets/sheet3.xml"].replace(text("A7","South"),
        text("A7","Wrong tab")+'<c r="C7"><v>3</v></c>')
    for row,label in [(2,"East"),(3,"West")]:
        cell = text(f"A{row}",label)
        markers = markers.replace(cell, cell+f'<c r="B{row}"><v>1</v></c>')
    parts["xl/worksheets/sheet3.xml"] = markers
    write_fixture("index-series.xlsx",parts)


def scatter_axes():
    columns = [[-2,2,6], [2,5,8], [10,0], [4,6]]
    parts = drawing_workbook()
    rows = ""
    for i in range(3):
        cells = ''.join(f'<c r="{col}{i+2}"><v>{values[i]}</v></c>'
                        for col,values in zip("ABCD",columns) if i < len(values))
        rows += f'<row r="{i+2}">{cells}</row>'
    for index,data in [(2,rows), (3,"")]:
        parts[f'xl/worksheets/sheet{index}.xml'] = f'<worksheet xmlns="{S}"><sheetData>{data}</sheetData></worksheet>'

    def chart(linked):
        def vector(n):
            col, values = "ABCD"[n], columns[n]
            points = f'<c:ptCount val="{len(values)}"/>' + ''.join(
                f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i,v in enumerate(values))
            if not linked:
                return f'<c:numLit>{points}</c:numLit>'
            ref = "'Q1''s Data'!$%s$2:$%s$%d" % (col,col,len(values)+1)
            return f'<c:numRef><c:f>{ref}</c:f><c:numCache>{points}</c:numCache></c:numRef>'
        series = ""
        for i,(name,color) in enumerate([("West","336699"),("East","D97706")]):
            fill = f'<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>'
            series += (f'<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:v>{name}</c:v></c:tx>'
                       f'<c:spPr>{fill}<a:ln><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val="circle"/>'
                       f'<c:size val="7"/><c:spPr>{fill}</c:spPr></c:marker>'
                       f'<c:xVal>{vector(i*2)}</c:xVal><c:yVal>{vector(i*2+1)}</c:yVal></c:ser>')
        axes = ""
        for i,pos,orientation,low in [(1,"b","maxMin",-2),(2,"l","minMax",0)]:
            axes += (f'<c:valAx><c:axId val="{i}"/><c:scaling><c:orientation val="{orientation}"/>'
                     f'<c:max val="10"/><c:min val="{low}"/></c:scaling><c:axPos val="{pos}"/>'
                     f'<c:crossAx val="{3-i}"/><c:majorUnit val="2"/></c:valAx>')
        return (f'<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart><c:plotArea><c:layout/>'
                f'<c:scatterChart><c:scatterStyle val="marker"/>{series}<c:axId val="1"/><c:axId val="2"/>'
                f'</c:scatterChart>{axes}</c:plotArea><c:dispBlanksAs val="gap"/></c:chart></c:chartSpace>')
    parts["xl/charts/chart1.xml"] = chart(True)
    write_fixture("scatter-axes.xlsx",parts)
    chart_deck("scatter-axes.pptx", chart(False))


def chart_deck(name, chart, workbook=None):
    graphic = (f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="2" name="Chart"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
               f'<p:xfrm>{frame((100,90,720,480))}</p:xfrm><a:graphic><a:graphicData uri="{C}"><c:chart xmlns:c="{C}" r:id="plot"/>'
               '</a:graphicData></a:graphic></p:graphicFrame>')
    parts = {"ppt/charts/chart1.xml": chart}
    types = '<Override PartName="/ppt/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>'
    if workbook is not None:
        parts["ppt/embeddings/chart1.xlsx"] = fixture_bytes(workbook)
        parts["ppt/charts/_rels/chart1.xml.rels"] = rels(("table", "package", "../embeddings/chart1.xlsx", False))
        types += '<Override PartName="/ppt/embeddings/chart1.xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/>'
    drawing_deck(name, graphic, stripes_png(), parts, types,
                 f'<Relationship Id="plot" Type="{R}/chart" Target="../charts/chart1.xml"/>')


def label_positions():
    parts = worksheet_parts('<sheet name="Data" sheetId="1" r:id="rId1"/>', "", 1)
    parts["[Content_Types].xml"] = parts["[Content_Types].xml"].replace("</Types>",
        '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>')
    parts["xl/_rels/workbook.xml.rels"] = rels(("rId1","worksheet","worksheets/sheet1.xml",False),
                                             ("rId2","styles","styles.xml",False))
    parts["xl/styles.xml"] = f"""<styleSheet xmlns="{S}"><cellXfs count="2"><xf numFmtId="0"/>
    <xf numFmtId="10" applyNumberFormat="1"/></cellXfs></styleSheet>"""
    labels = list("ABCD")
    first = [0.25,-0.5,0.75,-0.625]
    second = [0.45,-0.8,0.6,-0.35]
    rows = "".join(f'<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>{label}</t></is></c>'
                   f'<c r="B{r}"><v>{a}</v></c><c r="C{r}" s="1"><v>{b}</v></c></row>'
                   for r,(label,a,b) in enumerate(zip(labels,first,second),2))
    parts["xl/worksheets/sheet1.xml"] = f'<worksheet xmlns="{S}"><sheetData>{rows}</sheetData></worksheet>'
    chart_labels = ('<c:dLbls><c:numFmt formatCode="0.0%;[Red](0.0%)" sourceLinked="0"/>'
                    '<c:dLblPos val="outEnd"/><c:showVal val="1"/></c:dLbls>')
    series_labels = """<c:dLbls>
      <c:dLbl><c:idx val="1"/><c:numFmt formatCode="0.000;[Red](0.000)" sourceLinked="0"/><c:dLblPos val="inEnd"/><c:showVal val="1"/></c:dLbl>
      <c:dLbl><c:idx val="2"/><c:dLblPos val="inBase"/><c:showVal val="1"/><c:showCatName val="1"/><c:separator> / </c:separator></c:dLbl>
      <c:dLbl><c:idx val="3"/><c:delete val="1"/></c:dLbl>
      <c:numFmt formatCode="0.0000" sourceLinked="1"/><c:dLblPos val="ctr"/><c:showVal val="1"/></c:dLbls>"""
    series = ""
    for i,(col,name,rgb,values) in enumerate([("B","Forecast","336699",first),("C","Result","D97706",second)]):
        cat = series_reference("str","Data!$A$2:$A$5",labels)
        val = series_reference("num",f"Data!${col}$2:${col}$5",values)
        code = "0.00%" if i else "General"
        val = val.replace("<c:numCache>", f"<c:numCache><c:formatCode>{code}</c:formatCode>")
        series += (f'<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:v>{name}</c:v></c:tx>'
                   f'<c:spPr><a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill></c:spPr>'
                   f'{series_labels if i else ""}<c:cat>{cat}</c:cat><c:val>{val}</c:val></c:ser>')
    chart = CHART.split("<c:ser>")[0]+series+chart_labels+CHART.split("</c:ser>")[1]
    chart = (chart.replace("<c:chartSpace ", f'<c:chartSpace xmlns:r="{R}" ')
             .replace("Regional sales", "Quarterly margin")
             .replace('</c:scaling><c:axPos val="l"/>','<c:max val="1"/><c:min val="-1"/></c:scaling><c:axPos val="l"/>')
             .replace("</c:chartSpace>", '<c:externalData r:id="table"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>'))
    chart_deck("label-positions.pptx", chart, parts)


def embedded_formulas():
    entries = """<sheet name="Inputs" sheetId="1" r:id="rId1"/><sheet name="Q1's Net" sheetId="2" r:id="rId2"/>"""
    names = """<definedNames>
      <definedName name="Rate">Inputs!$D$8</definedName>
      <definedName name="Regions">Inputs!$D$5:$E$5,'Q1''s Net'!$H$5</definedName>
      <definedName name="Headline">INDEX(('Q1''s Net'!$B$8:$F$8,'Q1''s Net'!$B$9:$F$9),1,2,'Inputs'!$B$2)</definedName>
      <definedName name="SelectedRow">INDEX('Inputs'!$D$6:$F$7,'Inputs'!$B$2,0)</definedName>
      <definedName name="SelectedColumn">INDEX('Inputs'!$D$6:$F$7,0,'Inputs'!$B$2)</definedName>
      <definedName name="WindowData">INDEX(SourceAlias,PickAxis,PickAxis):INDEX(SourceAlias,PickAxis,3)</definedName>
      <definedName name="SourceAlias">MatrixSource</definedName>
      <definedName name="PickAxis">Inputs!$B$2</definedName>
      <definedName name="MatrixSource">Inputs!$D$6:$F$7</definedName>
      <definedName name="SalesOrigin">'Q1''s Net'!$C$9</definedName>
      <definedName name="Totals">Inputs!$D$6:$F$6</definedName>
      <definedName name="Totals" localSheetId="1">OFFSET(SalesOrigin,0,'Inputs'!$B$3,1,COUNTA('Q1''s Net'!$C$9:$J$9)-1)</definedName>
    </definedNames>"""
    parts = worksheet_parts(entries, names, 2)
    parts["xl/worksheets/sheet1.xml"] = f"""<worksheet xmlns="{S}">
    <cols><col min="4" max="4" width="24" customWidth="1"/></cols><sheetData>
    <row r="2"><c r="B2"><v>2</v></c><c r="G2"><f>SUM(SelectedRow)</f><v>-999</v></c><c r="H2"><f>SUM(SelectedColumn)</f><v>-999</v></c><c r="I2"><f>SUM(WindowData)</f><v>-999</v></c></row>
    <row r="3"><c r="B3"><v>1</v></c></row>
    <row r="5"><c r="D5" t="inlineStr"><is><t>North</t></is></c><c r="E5" t="inlineStr"><is><t>East</t></is></c><c r="F5" t="inlineStr"><is><t>Skipped</t></is></c><c r="H5" t="inlineStr"><is><t>Wrong tab</t></is></c></row>
    <row r="6"><c r="D6"><v>3</v></c><c r="E6"><v>7</v></c><c r="F6"><v>4</v></c></row>
    <row r="7"><c r="D7"><v>23</v></c><c r="E7"><v>13</v></c><c r="F7"><v>17</v></c></row>
    <row r="8"><c r="D8"><v>2</v></c></row>
    <row r="12" ht="30" customHeight="1"><c r="H12" t="inlineStr"><is><t>Audit trail</t></is></c></row>
    </sheetData><mergeCells count="1"><mergeCell ref="H12:J12"/></mergeCells></worksheet>"""
    # Chart (10,20,5) and formula caches (99,99,99) must both be ignored.
    cells = ''.join(f'<c r="{col}9"><f>Inputs!{col}6*Rate</f><v>99</v></c>' for col in "DEF")
    parts["xl/worksheets/sheet2.xml"] = f"""<worksheet xmlns="{S}"><sheetData>
    <row r="5"><c r="H5" t="inlineStr"><is><t>South</t></is></c></row>
    <row r="8"><c r="C8" t="inlineStr"><is><t>Adjusted net</t></is></c></row>
    <row r="9"><c r="C9" t="inlineStr"><is><t>Net sales</t></is></c>{cells}</row></sheetData></worksheet>"""
    chart = (CHART.replace("<c:chartSpace ", f'<c:chartSpace xmlns:r="{R}" ')
             .replace("<c:v>Sales</c:v>", """<c:strRef><c:f>[0]!Headline</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Stale</c:v></c:pt></c:strCache></c:strRef>""")
             .replace("'Data'!$A$2:$A$4", "[0]!Regions")
             .replace("'Data'!$B$2:$B$4", "'Q1''s Net'!Totals")
             .replace("</c:chartSpace>", '<c:externalData r:id="table"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>'))
    chart_deck("embedded-formulas.pptx", chart, parts)


def array_formulas():
    from xml.sax.saxutils import escape
    parts = worksheet_parts('<sheet name="Arrays" sheetId="1" r:id="rId1"/>',
                            '<calcPr fullCalcOnLoad="1"/>', 1)
    formulas = {
        "C2": ("C2:D4", "A2:B4*2"),
        "E2": ("E2:E4", "A2:A4*B2:B4"),
        "F2": ("F2", "SUM(A2:A4*B2:B4)"),
        "F3": (None, "SUM(C2:E4)"),
        "F4": (None, "D4+E2"),
        "G2": ("G2:G4", "IF(A2:A4>2,B2:B4,0)"),
        "H2": ("H2:H4", "B2:B4/(A2:A4-3)"),
    }
    rows = []
    for i,(a,b) in enumerate([(2,8),(3,6),(4,12)], 2):
        row = f'<row r="{i}"><c r="A{i}"><v>{a}</v></c><c r="B{i}"><v>{b}</v></c>'
        for column in "CDEFGH":
            address = column + str(i)
            if address == "D3":
                continue  # A covered cell without a source cache.
            row += f'<c r="{address}">'
            if address in formulas:
                area, expression = formulas[address]
                attrs = f' t="array" ref="{area}"' if area else ''
                row += f'<f{attrs}>{escape(expression)}</f>'
            row += '<v>-999</v></c>'
        rows.append(row + '</row>')
    parts["xl/worksheets/sheet1.xml"] = f'<worksheet xmlns="{S}"><sheetData>{"".join(rows)}</sheetData></worksheet>'
    write_fixture("arrays.xlsx", parts)


def formula_errors():
    parts = worksheet_parts('<sheet name="Tests" sheetId="1" r:id="rId1"/><sheet name="Other" sheetId="2" r:id="rId2"/>',
                            '<calcPr fullCalcOnLoad="1" iterate="0"/>', 2)
    for index, cells in enumerate((
        '<c r="A1"><f>Other!A1+1</f><v>-999</v></c><c r="B1"><f>MISSINGFUNC(D1)</f><v>-999</v></c>'
        '<c r="C1"><f>IFERROR(B1,17)</f><v>-999</v></c><c r="D1"><v>4</v></c>'
        '<c r="E1"><f>A1*2</f><v>-999</v></c><c r="F1"><f>D1+2</f><v>-999</v></c>',
        '<c r="A1"><f>Tests!A1+1</f><v>-999</v></c>',
    ), 1):
        parts[f"xl/worksheets/sheet{index}.xml"] = f'<worksheet xmlns="{S}"><sheetData><row r="1">{cells}</row></sheetData></worksheet>'
    write_fixture("formula-errors.xlsx", parts)


def functions():
    import json
    from xml.sax.saxutils import escape

    catalog = json.loads((HERE.parents[3] / "tests/office/formulas.json").read_text(encoding="utf-8"))
    def cell(address, value, kind="n"):
        if kind == "formula":
            # A stale numeric cache even for boolean, string and error results.
            return f'<c r="{address}"><f>{escape(value)}</f><v>-999</v></c>'
        if kind == "text":
            return f'<c r="{address}" t="inlineStr"><is><t>{escape(value)}</t></is></c>'
        return f'<c r="{address}" t="{kind}"><v>{value}</v></c>'

    data = {
        2: cell("A2",4) + cell("B2",1) + cell("C2","one","text"),
        3: cell("A3",8) + cell("B3",3) + cell("C3","$A$2*10","formula"),
        4: cell("A4","90","text") + cell("B4",7),
        5: cell("A5",1,"b"), 7: cell("A7","#N/A","e"), 8: cell("A8",-2.5),
    }
    rows = ['<row r="1">' + ''.join(cell(col+"1", label,"text") for col,label in
            zip("ABCDEFGH", ["Input","Key","Return","Normal","Blank","Error","Boundary","Function"])) + '</row>']
    for r, item in enumerate(catalog, 2):
        assert len(item["cases"]) == 4
        formulas = ''.join(cell(f"{col}{r}", case[0], "formula") for col,case in zip("DEFG",item["cases"]))
        rows.append(f'<row r="{r}">{data.get(r,"")}{formulas}{cell(f"H{r}",item["name"],"text")}</row>')
    for epoch in [1900,1904]:
        parts = worksheet_parts('<sheet name="Tests" sheetId="1" r:id="rId1"/>', '<calcPr fullCalcOnLoad="1"/>', 1,
                                f'<workbookPr date1904="{int(epoch == 1904)}"/>')
        parts["xl/worksheets/sheet1.xml"] = f'<worksheet xmlns="{S}"><sheetData>{"".join(rows)}</sheetData></worksheet>'
        write_fixture(f"functions-{epoch}.xlsx",parts)


def rich_colors():
    parts = worksheet_parts('<sheet name="Runs" sheetId="1" r:id="rId1"/>', """
<definedNames><definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'Runs'!$A$1:$B$8</definedName></definedNames>""", 1)
    parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>',
        '<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>'
        '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>')
    parts['xl/_rels/workbook.xml.rels'] = rels(('rId1','worksheet','worksheets/sheet1.xml',False),
        ('rId2','sharedStrings','sharedStrings.xml',False), ('rId3','styles','styles.xml',False))
    parts['xl/styles.xml'] = f"""<styleSheet xmlns="{S}">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><color rgb="FF3366FF"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="2"><xf numFmtId="0" xfId="0"/><xf fontId="1" applyFont="1" xfId="0"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
<dxfs count="1"><dxf><font><color rgb="FF3366FF"/></font><fill><patternFill patternType="solid"><fgColor rgb="FF3366FF"/></patternFill></fill></dxf></dxfs></styleSheet>"""
    def run(text, color=None):
        props = f'<rPr><color {color}/></rPr>' if color else ''
        return f'<r>{props}<t xml:space="preserve">{text}</t></r>'

    blue, red, black, auto = 'rgb="FF3366FF"', 'rgb="FFDD2233"', 'rgb="FF000000"', 'auto="1"'
    prefix, middle, suffix = '\u7532 &amp; ', 'blue', ' \U0001f600'
    rich = run(prefix) + run(middle, blue) + run(suffix, red)
    parts['xl/sharedStrings.xml'] = f'<sst xmlns="{S}" count="3" uniqueCount="2"><si><t>{prefix}{middle}{suffix}</t></si><si>{rich}</si></sst>'
    rows = ['<row r="1"><c r="A1" t="inlineStr"><is><t>Label</t></is></c><c r="B1" t="inlineStr"><is><t>Text</t></is></c></row>']
    for r, body in enumerate([1, 0, run('one', red) + run('two', blue), run('red', red) + run('black', black),
                              run('auto', auto) + run('black', black), 1, None], 2):
        hidden = '' if r in (2, 4, 7) else ' hidden="1"'
        style = ' s="1"' if r in (5, 6) else ''
        if isinstance(body, int):
            cell = f'<c r="B{r}" t="s"><v>{body}</v></c>'
        else:
            cell = f'<c r="B{r}"{style} t="inlineStr"><is>{body}</is></c>' if body else ''
        rows.append(f'<row r="{r}"{hidden}><c r="A{r}" t="inlineStr"><is><t>RUN{r}</t></is></c>{cell}</row>')
    parts['xl/worksheets/sheet1.xml'] = f"""<worksheet xmlns="{S}"><sheetPr filterMode="1"/>
<cols><col min="1" max="2" width="28" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData>
<autoFilter ref="A1:B8"><filterColumn colId="1"><colorFilter cellColor="0" dxfId="0"/></filterColumn></autoFilter></worksheet>"""
    write_fixture('rich-colors.xlsx', parts)


def colored_rows():
    entries = '<sheet name="Fill" sheetId="1" r:id="rId1"/><sheet name="Font" sheetId="2" r:id="rId2"/>'
    names = """<definedNames>
<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'Fill'!$A$1:$B$8</definedName>
<definedName name="_xlnm._FilterDatabase" localSheetId="1" hidden="1">'Font'!$A$1:$B$8</definedName>
</definedNames>"""
    parts = worksheet_parts(entries, names, 2)
    parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>',
        '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>')
    parts['xl/_rels/workbook.xml.rels'] = rels(('rId1','worksheet','worksheets/sheet1.xml',False),
        ('rId2','worksheet','worksheets/sheet2.xml',False), ('rId3','styles','styles.xml',False))
    parts['xl/styles.xml'] = f"""<styleSheet xmlns="{S}">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><color rgb="FF3366FF"/></font></fonts>
<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>
<fill><patternFill patternType="solid"><fgColor rgb="FF22CC66"/></patternFill></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="4"><xf numFmtId="0" xfId="0"/><xf fillId="2" applyFill="1" xfId="0"/>
<xf fontId="1" applyFont="1" xfId="0"/><xf fontId="1" fillId="2" applyFill="1" applyFont="1" xfId="0"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
<dxfs count="3"><dxf><font><color rgb="FF3366FF"/></font></dxf>
<dxf><fill><patternFill><bgColor rgb="FF22CC66"/></patternFill></fill></dxf>
<dxf><fill><patternFill><bgColor rgb="FFDD2233"/></patternFill></fill></dxf></dxfs></styleSheet>"""
    def text(address, value):
        return f'<c r="{address}" t="inlineStr"><is><t>{value}</t></is></c>'

    for i, visible, criterion in [(1, (2, 4, 5), 'dxfId="1"'), (2, (3, 4, 7), 'cellColor="0" dxfId="0"')]:
        rows = [f'<row r="1">{text("A1","Label")}{text("B1","Score")}</row>']
        for r, (style, value) in enumerate([(1, 10), (2, 20), (3, 30), (1, None), (1, 60), (2, 70), (0, 40)], 2):
            hidden = '' if r in visible else ' hidden="1"'
            number = '' if value is None else f'<v>{value}</v>'
            rows.append(f'<row r="{r}"{hidden}>{text(f"A{r}",f"SHADE{r}")}<c r="B{r}" s="{style}">{number}</c></row>')
        parts[f'xl/worksheets/sheet{i}.xml'] = f"""<worksheet xmlns="{S}">
<sheetPr filterMode="1"/><cols><col min="1" max="2" width="20" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData>
<autoFilter ref="A1:B8"><filterColumn colId="1"><colorFilter {criterion}/></filterColumn></autoFilter>
<conditionalFormatting sqref="B2:B8"><cfRule type="cellIs" operator="greaterThan" dxfId="2" priority="1"><formula>50</formula></cfRule></conditionalFormatting>
</worksheet>"""
    write_fixture('colored.xlsx', parts)


def grouped_dates():
    from datetime import datetime
    entries = '<sheet name="Data" sheetId="1" r:id="rId1"/>'
    names = """<definedNames>
<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'Data'!$A$1:$B$11</definedName>
</definedNames>"""
    def text(address, value):
        return f'<c r="{address}" t="inlineStr"><is><t>{value}</t></is></c>'

    for system, epoch in [(1900, datetime(1899, 12, 30)), (1904, datetime(1904, 1, 1))]:
        parts = worksheet_parts(entries, names, 1, f'<workbookPr date1904="{int(system==1904)}"/>')
        parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>',
            '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>')
        parts['xl/_rels/workbook.xml.rels'] = rels(('rId1','worksheet','worksheets/sheet1.xml',False),
                                                 ('rId2','styles','styles.xml',False))
        parts['xl/styles.xml'] = f"""<styleSheet xmlns="{S}">
<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="2"><xf numFmtId="0" xfId="0"/><xf numFmtId="22" applyNumberFormat="1" xfId="0"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"""
        rows=[f'<row r="1">{text("A1","Label")}{text("B1","When")}</row>']
        for i,(label,value) in enumerate([
            ('JANEND',datetime(2024,1,31)), ('FEBSTART',datetime(2024,2,1)),
            ('LEAPDAY',datetime(2024,2,29,23,59)), ('OTHER',datetime(2024,3,1)),
            ('MINUTE',datetime(2025,1,1,9,30,20)), ('AFTERMIN',datetime(2025,1,1,9,31)),
            ('BLANKROW',None), ('STRINGROW','Later'), ('LOOKALIKE','2024-02-01'),
            ('OLD',datetime(2023,2,1)),
        ],2):
            hidden = '' if i in (3,4,6,8,9) else ' hidden="1"'
            if isinstance(value,datetime):
                serial=(value-epoch).total_seconds()/86400
                cell=f'<c r="B{i}" s="1"><v>{serial}</v></c>'
            else:
                cell='' if value is None else text(f'B{i}',value)
            rows.append(f'<row r="{i}"{hidden}>{text(f"A{i}",label)}{cell}</row>')
        parts['xl/worksheets/sheet1.xml'] = f"""<worksheet xmlns="{S}">
<sheetPr filterMode="1"/><cols><col min="1" max="2" width="26" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData>
<autoFilter ref="A1:B11"><filterColumn colId="1"><filters blank="1"><filter val="Later"/>
<dateGroupItem year="2024" month="2" dateTimeGrouping="month"/>
<dateGroupItem year="2025" month="1" day="1" hour="9" minute="30" dateTimeGrouping="minute"/>
</filters></filterColumn></autoFilter></worksheet>"""
        write_fixture(f'grouped-{system}.xlsx', parts)


def ranked_rows():
    entries = '<sheet name="Data" sheetId="1" r:id="rId1"/>'
    names = """<definedNames>
<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'Data'!$B$2:$C$10</definedName>
</definedNames>"""
    parts = worksheet_parts(entries, names, 1)
    for file, visible, rule in [
        ('ranked.xlsx', (4, 5, 6), '<top10 val="2" filterVal="70"/>'),
        ('ranked-low.xlsx', (8, 9, 10), '<top10 top="0" percent="1" val="25" filterVal="10"/>'),
    ]:
        rows = ['<row r="2"><c r="B2" t="inlineStr"><is><t>Label</t></is></c>'
                '<c r="C2" t="inlineStr"><is><t>Score</t></is></c></row>']
        for i, score in enumerate((40, 70, 90, 70, 25, 5, 10, 10), 3):
            hidden = ' hidden="1"' if i not in visible else ''
            rows.append(f'<row r="{i}"{hidden}><c r="B{i}" t="inlineStr"><is><t>ITEM{i}</t></is></c>'
                        f'<c r="C{i}"><v>{score}</v></c></row>')
        parts['xl/worksheets/sheet1.xml'] = f"""<worksheet xmlns="{S}">
    <sheetPr filterMode="1"/><sheetData>{''.join(rows)}</sheetData>
    <autoFilter ref="B2:C10"><filterColumn colId="1">{rule}</filterColumn></autoFilter>
    </worksheet>"""
        write_fixture(file, parts)


def filtered_rows():
    entries = '<sheet name="Data" sheetId="1" r:id="rId1"/>'
    parts = worksheet_parts(entries, '''<definedNames>
<definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1">'Data'!$B$2:$D$9</definedName>
</definedNames>''', 1)

    def text(address, value):
        return f'<c r="{address}" t="inlineStr"><is><t>{value}</t></is></c>'

    rows = [f'<row r="1">{text("B1","OUTSIDE")}</row>',
            f'<row r="2">{text("B2","Group")}{text("C2","Score")}{text("D2","Label")}</row>']
    for i, (group, score, label) in enumerate([
        ('East', 12, 'PASSA'), ('West', 15, 'BYVALUE'), ('East', 5, 'BYLOW'),
        ('East', 20, 'MANUAL'), ('East', 22, 'PASSB'), ('', 19, 'BLANK'), ('East', 40, 'BYHIGH'),
    ], 3):
        attrs = ' hidden="1"' if i in (4, 5, 6, 9) else ''
        key = text(f'B{i}', group) if group else ''
        rows.append(f'<row r="{i}"{attrs}>{key}<c r="C{i}"><v>{score}</v></c>{text(f"D{i}", label)}</row>')
    rows.append(f'<row r="10">{text("B10","TOTAL")}<c r="C10"><f>SUM(C3:C9)</f><v>-1</v></c></row>')
    rows.append(f'<row r="11" hidden="1">{text("B11","OUTMANUAL")}</row>')
    parts['xl/worksheets/sheet1.xml'] = f'''<worksheet xmlns="{S}">
<sheetPr filterMode="1"/><cols><col min="2" max="4" width="20" customWidth="1"/></cols>
<sheetData>{''.join(rows)}</sheetData>
<autoFilter ref="B2:D9">
<filterColumn colId="0"><filters blank="1"><filter val="East"/></filters></filterColumn>
<filterColumn colId="1"><customFilters and="1">
<customFilter operator="greaterThanOrEqual" val="10"/><customFilter operator="lessThan" val="30"/>
</customFilters></filterColumn></autoFilter></worksheet>'''
    write_fixture('filtered.xlsx', parts)


def visibility():
    sheets = [
        ('Inputs', 'hidden', 'HIDDENINPUT', '<c r="B1"><v>7</v></c>'),
        ('Overview', 'visible', 'OVERVIEW', '<c r="B1"><f>Inputs!B1+Internal!B1</f><v>-1</v></c>'),
        ('Internal', 'veryHidden', 'DEEPINPUT', '<c r="B1"><v>11</v></c>'),
        ('Notes', 'visible', 'NOTES', ''),
    ]
    entries = ''.join(f'<sheet name="{name}" state="{state}" sheetId="{i}" r:id="rId{i}"/>'
                      for i, (name, state, _, _) in enumerate(sheets, 1))
    parts = worksheet_parts(entries, '<definedNames><definedName name="SecretInput">Internal!$B$1</definedName></definedNames>',
                            len(sheets), '<bookViews><workbookView activeTab="1"/></bookViews>')
    for i, (_, _, label, cells) in enumerate(sheets, 1):
        parts[f'xl/worksheets/sheet{i}.xml'] = f'''<worksheet xmlns="{S}"><cols><col min="1" max="1" width="22" customWidth="1"/></cols><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>{label}</t></is></c>{cells}</row>
</sheetData></worksheet>'''
    write_fixture('visibility.xlsx', parts)


def scoped_names():
    # Stale caches make readers that skip recalculation observable.
    sheets = [('West', 2, 3), ('East', 7, 11), ('Report', 31, 41)]
    entries = ''.join(f'<sheet name="{name}" sheetId="{i}" r:id="rId{i}"/>' for i, (name, _, _) in enumerate(sheets, 1))
    parts = worksheet_parts(entries, '''<definedNames>
<definedName name="Rates">'Report'!$A$1:$A$2</definedName>
<definedName name="Rates" localSheetId="0">'West'!$A$1:$A$2</definedName>
<definedName name="Rates" localSheetId="1">'East'!$A$1:$A$2</definedName>
<definedName name="OffsetValue" localSheetId="0">'East'!$A$1</definedName>
</definedNames>''', len(sheets))
    for i, (name, a, b) in enumerate(sheets, 1):
        extra = '<c r="C1"><f>OffsetValue+1</f><v>-1</v></c>' if name == 'West' else ''
        parts[f'xl/worksheets/sheet{i}.xml'] = f'''<worksheet xmlns="{S}"><sheetData>
<row r="1"><c r="A1"><v>{a}</v></c><c r="B1"><f>SUM(Rates)</f><v>-1</v></c>{extra}</row>
<row r="2"><c r="A2"><v>{b}</v></c></row></sheetData></worksheet>'''
    write_fixture('scopes.xlsx', parts)


def xlsx():
    parts = {
        '[Content_Types].xml': '''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/xl/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/><Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/><Override PartName="/xl/pivotTables/pivotTable1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml"/><Override PartName="/xl/pivotCache/pivotCacheDefinition1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml"/></Types>''',
        '_rels/.rels': rels(('r1','officeDocument','xl/workbook.xml',False)),
        'xl/workbook.xml': f'''<workbook xmlns="{S}" xmlns:r="{R}"><workbookPr/><sheets><sheet name="Data" sheetId="1" r:id="s1"/><sheet name="Summary" sheetId="2" r:id="s2"/></sheets><definedNames><definedName name="SalesValues">'Data'!$B$2:$B$4</definedName><definedName name="RegionColumn">OFFSET(Data!$A$1,0,0,4,1)</definedName><definedName name="UnsupportedFormula">INDIRECT("Data!A1")</definedName></definedNames><pivotCaches><pivotCache cacheId="0" r:id="pc1"/></pivotCaches></workbook>''',
        'xl/_rels/workbook.xml.rels': rels(('s1','worksheet','worksheets/sheet1.xml',False),('s2','worksheet','worksheets/sheet2.xml',False),('st','styles','styles.xml',False),('th','theme','theme/theme1.xml',False),('pc1','pivotCacheDefinition','pivotCache/pivotCacheDefinition1.xml',False)),
        'xl/styles.xml': f'''<styleSheet xmlns="{S}"><numFmts count="1"><numFmt numFmtId="164" formatCode="0.00%"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><i/><u/><sz val="16"/><color theme="4"/><name val="Georgia"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFEECC"/></patternFill></fill></fills><borders count="2"><border/><border><left style="thin"><color rgb="FF123456"/></left><bottom style="double"><color theme="4"/></bottom></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="164" fontId="1" fillId="2" borderId="1" xfId="0" applyAlignment="1"><alignment horizontal="center" vertical="top" wrapText="1"/></xf><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles><dxfs count="1"><dxf><font><b/><color rgb="FFAA0000"/></font><fill><patternFill patternType="solid"><fgColor rgb="FFFFCCCC"/></patternFill></fill></dxf></dxfs></styleSheet>''',
        'xl/theme/theme1.xml': THEME,
        'xl/worksheets/sheet1.xml': f'''<worksheet xmlns="{S}" xmlns:r="{R}"><dimension ref="A1:D4"/><sheetViews><sheetView workbookViewId="0"><pane xSplit="1" ySplit="1" state="frozen" topLeftCell="B2"/></sheetView></sheetViews><cols><col min="1" max="1" width="20" customWidth="1"/></cols><sheetData><row r="1" ht="30" customHeight="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Sales</t></is></c><c r="C1"><f>SUM(B2:B4)</f><v>35</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>East</t></is></c><c r="B2" s="1"><v>10</v></c><c r="D2" s="2"><v>45292</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>West</t></is></c><c r="B3"><v>20</v></c></row><row r="4"><c r="A4" t="inlineStr"><is><t>East</t></is></c><c r="B4"><v>5</v></c></row></sheetData><conditionalFormatting sqref="B2:B4"><cfRule type="cellIs" operator="greaterThan" dxfId="0" priority="1"><formula>9</formula></cfRule><cfRule type="dataBar" priority="2"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF00AAFF"/></dataBar></cfRule></conditionalFormatting><dataValidations count="2"><dataValidation type="whole" operator="between" sqref="B2:B4" prompt="Enter sales" error="Out of range"><formula1>0</formula1><formula2>100</formula2></dataValidation><dataValidation type="list" sqref="D3"><formula1>SalesValues</formula1></dataValidation></dataValidations><drawing r:id="dr"/></worksheet>''',
        'xl/worksheets/_rels/sheet1.xml.rels': rels(('dr','drawing','../drawings/drawing1.xml',False)),
        'xl/drawings/drawing1.xml': f'''<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="{A}" xmlns:c="{C}" xmlns:r="{R}"><xdr:twoCellAnchor><xdr:from><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>12</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>16</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="1" name="Chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm/><a:graphic><a:graphicData uri="{C}"><c:chart r:id="ch"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>''',
        'xl/drawings/_rels/drawing1.xml.rels': rels(('ch','chart','../charts/chart1.xml',False)),
        'xl/charts/chart1.xml': CHART,
        'xl/worksheets/sheet2.xml': f'''<worksheet xmlns="{S}" xmlns:r="{R}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Total Sales</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>East</t></is></c><c r="B2"><v>15</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>West</t></is></c><c r="B3"><v>20</v></c></row></sheetData></worksheet>''',
        'xl/worksheets/_rels/sheet2.xml.rels': rels(('pt','pivotTable','../pivotTables/pivotTable1.xml',False)),
        'xl/pivotTables/_rels/pivotTable1.xml.rels': rels(('cache','pivotCacheDefinition','../pivotCache/pivotCacheDefinition1.xml',False)),
        'xl/pivotTables/pivotTable1.xml': f'''<pivotTableDefinition xmlns="{S}" name="RegionalTotals" cacheId="0" dataCaption="Sales"><location ref="A1:B3" firstHeaderRow="0" firstDataRow="1" firstDataCol="1"/><pivotFields count="2"><pivotField axis="axisRow"/><pivotField dataField="1"/></pivotFields><rowFields count="1"><field x="0"/></rowFields><dataFields count="1"><dataField name="Total Sales" fld="1" subtotal="sum"/></dataFields></pivotTableDefinition>''',
        'xl/pivotCache/pivotCacheDefinition1.xml': f'''<pivotCacheDefinition xmlns="{S}" recordCount="3" refreshOnLoad="1"><cacheSource type="worksheet"><worksheetSource ref="A1:B4" sheet="Data"/></cacheSource><cacheFields count="2"><cacheField name="Region"><sharedItems><s v="East"/><s v="West"/></sharedItems></cacheField><cacheField name="Sales"><sharedItems containsNumber="1"><n v="10"/><n v="20"/><n v="5"/></sharedItems></cacheField></cacheFields></pivotCacheDefinition>''',
    }
    write_fixture('external-rich.xlsx', parts)
    # A normal workbook relationship addresses rich runs in the shared table.
    parts['xl/sharedStrings.xml']=f'<sst xmlns="{S}" count="2" uniqueCount="1"><si><r><rPr><b/></rPr><t>E</t></r><r><rPr><i/></rPr><t>ast</t></r></si></sst>'
    parts['xl/_rels/workbook.xml.rels']=parts['xl/_rels/workbook.xml.rels'].replace('</Relationships>',f'<Relationship Id="sst" Type="{R}/sharedStrings" Target="sharedStrings.xml"/></Relationships>')
    parts['[Content_Types].xml']=parts['[Content_Types].xml'].replace('</Types>','<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>')
    parts['xl/worksheets/sheet1.xml']=parts['xl/worksheets/sheet1.xml'].replace('<c r="A2" t="inlineStr"><is><t>East</t></is></c>','<c r="A2" t="s"><v>0</v></c>').replace('<c r="A4" t="inlineStr"><is><t>East</t></is></c>','<c r="A4" t="s"><v>0</v></c>')
    write_fixture('external-shared-rich.xlsx',parts)


def xfrm(x,y,w,h,rot=0):
    return f'<a:xfrm rot="{rot*60000}"><a:off x="{x*9525}" y="{y*9525}"/><a:ext cx="{w*9525}" cy="{h*9525}"/></a:xfrm>'

def pptx():
    slide = f'''<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}" xmlns:c="{C}" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="F0F4F8"/></a:solidFill></p:bgPr></p:bg>{TREE}
<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr txBox="1"/><p:nvPr><p:ph type="title" idx="0"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="2400"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/></a:defRPr></a:pPr><a:r><a:rPr b="1"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:hlinkClick r:id="link"/></a:rPr><a:t>Rich </a:t></a:r><a:r><a:rPr i="1" u="sng"/><a:t>title</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:nvSpPr><p:cNvPr id="3" name="Shape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm(80,180,240,120,15)}<a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:ln w="19050"><a:solidFill><a:srgbClr val="123456"/></a:solidFill></a:ln></p:spPr></p:sp>
<p:pic><p:nvPicPr><p:cNvPr id="4" name="Picture" descr="Tiny red pixel"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="img"/><a:srcRect l="10000" t="5000" r="10000" b="0"/></p:blipFill><p:spPr>{xfrm(400,180,200,100)}</p:spPr></p:pic>
<p:grpSp><p:nvGrpSpPr><p:cNvPr id="5" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="762000" y="3810000"/><a:ext cx="3810000" cy="1905000"/><a:chOff x="0" y="0"/><a:chExt cx="1905000" cy="952500"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="6" name="Grouped ellipse"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm(10,20,50,30)}<a:prstGeom prst="ellipse"/><a:solidFill><a:srgbClr val="55AA55"/></a:solidFill></p:spPr></p:sp></p:grpSp>
<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="7" name="Chart"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="6667500" y="1714500"/><a:ext cx="4762500" cy="2857500"/></p:xfrm><a:graphic><a:graphicData uri="{C}"><c:chart r:id="chart"/></a:graphicData></a:graphic></p:graphicFrame>
<p:pic><p:nvPicPr><p:cNvPr id="8" name="External image"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:link="outside"/></p:blipFill><p:spPr>{xfrm(1000,550,100,100)}</p:spPr></p:pic>
<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="9" name="Unsupported SmartArt"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"/></a:graphic></p:graphicFrame>
</p:spTree></p:cSld><p:transition p14:dur="750"><p:fade/></p:transition><p:timing><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst><p:par><p:cTn id="2" presetID="10" nodeType="withEffect"><p:stCondLst><p:cond delay="120"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="3" dur="600"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>'''
    parts = {
        '[Content_Types].xml': '''<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/ppt/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/><Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/></Types>''',
        '_rels/.rels': rels(('r1','officeDocument','ppt/presentation.xml',False)),
        'ppt/presentation.xml': f'<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="master"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="slide"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>',
        'ppt/_rels/presentation.xml.rels': rels(('slide','slide','slides/slide1.xml',False),('master','slideMaster','slideMasters/slideMaster1.xml',False)),
        'ppt/slides/slide1.xml': slide,
        'ppt/slides/_rels/slide1.xml.rels': rels(('layout','slideLayout','../slideLayouts/slideLayout1.xml',False),('img','image','../media/pixel.png',False),('chart','chart','../charts/chart1.xml',False),('notes','notesSlide','../notesSlides/notesSlide1.xml',False),('link','hyperlink','https://example.org/safe',True),('outside','image','https://127.0.0.1:9/do-not-fetch.png',True)),
        'ppt/slideLayouts/slideLayout1.xml': f'<p:sldLayout xmlns:p="{P}" xmlns:a="{A}"><p:cSld>{TREE}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr txBox="1"/><p:nvPr><p:ph type="title" idx="0"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm(80,60,1100,80)}</p:spPr></p:sp></p:spTree></p:cSld></p:sldLayout>',
        'ppt/slideLayouts/_rels/slideLayout1.xml.rels': rels(('master','slideMaster','../slideMasters/slideMaster1.xml',False)),
        'ppt/slideMasters/slideMaster1.xml': f'<p:sldMaster xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld>{TREE}</p:spTree></p:cSld>{COLOR_MAP}<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="layout"/></p:sldLayoutIdLst></p:sldMaster>',
        'ppt/slideMasters/_rels/slideMaster1.xml.rels': rels(('theme','theme','../theme/theme1.xml',False),('layout','slideLayout','../slideLayouts/slideLayout1.xml',False)),
        'ppt/theme/theme1.xml': THEME,
        'ppt/media/pixel.png': base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg=='),
        'ppt/charts/chart1.xml': CHART,
        'ppt/notesSlides/notesSlide1.xml': f'<p:notes xmlns:p="{P}" xmlns:a="{A}"><p:cSld>{TREE}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Presenter notes</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>',
    }
    parts['ppt/notesSlides/_rels/notesSlide1.xml.rels'] = rels(('slide','slide','../slides/slide1.xml',False))
    write_fixture('external-rich.pptx',parts)

def motion_offsets():
    """A relative line with no path. Keep this deck independent of the Rust writer."""
    with ZipFile(HERE/'external-rich.pptx') as src:
        parts = {n: src.read(n) for n in src.namelist()}
    key = "ppt/slides/slide1.xml"
    xml = parts[key].decode()
    assert xml.count("<p:animEffect ") == 1
    xml = xml.replace('<p:animEffect transition="in" filter="fade">',
                      '<p:animMotion origin="layout" pathEditMode="relative" rAng="2700000" ptsTypes="Af">')
    start = '<p:by x="15500" y="-29000"/><p:from x="-3000" y="4000"/>'
    xml = xml.replace('</p:animEffect>', start + '<p:rCtr x="-5000" y="50000"/></p:animMotion>')
    assert "animEffect" not in xml
    parent = xml.replace(' origin="layout"', '').replace(
        start, '<p:by x="-5000" y="10000"/><p:from x="27000" y="58000"/><p:to x="52500" y="30000"/>')
    for name, slide in [('motion-offsets', xml), ('motion-parent', parent)]:
        write_fixture(name + '.pptx', {**parts, key: slide})


def stripes_png(rgba=False):
    import struct
    import zlib
    def chunk(name,data):
        return struct.pack(">I",len(data))+name+data+struct.pack(">I",zlib.crc32(name+data))
    stripes = bytes.fromhex("ff0000ff"*24+"00ff0080"*24+"0000ff40"*24+"ffff0000"*24 if rgba else
                            "ff0000"*24+"00ff00"*24+"0000ff"*24+"ffff00"*24)
    return (bytes.fromhex("89504e470d0a1a0a")+chunk(b'IHDR',struct.pack('>IIBBBBB',96,48,8,6 if rgba else 2,0,0,0))+
            chunk(b'IDAT',zlib.compress((b'\0'+stripes)*48))+chunk(b'IEND',b''))


def frame(rect,prefix=""):
    x,y,w,h=[v*9525 for v in rect]
    off,ext=("chOff","chExt") if prefix else ("off","ext")
    return f'<a:{off} x="{x}" y="{y}"/><a:{ext} cx="{w}" cy="{h}"/>'


def blank_deck(order, width=9144000, extra_types=""):
    """Create the shared theme, master and blank layout in presentation order."""
    slides = {}
    ids = ""
    for i in order:
        key = "S" if i == 1 else f"S{i}"
        slides[key] = f"slides/slide{i}.xml"
        ids += f'<p:sldId id="{i+407}" r:id="{key}"/>'
    ns=f'xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"'
    master='slideMasters/slideMaster1.xml'
    layout='slideLayouts/slideLayout1.xml'
    mime='application/vnd.openxmlformats-officedocument.'
    types='<Override PartName="/ppt/theme/theme1.xml" ContentType="'+mime+'theme+xml"/>'
    for kind,path in [('presentation.main','presentation.xml'),('slideMaster',master),('slideLayout',layout),*(('slide', path) for path in slides.values())]:
        types+=f'<Override PartName="/ppt/{path}" ContentType="{mime}presentationml.{kind}+xml"/>'
    types+=extra_types
    return {
        '[Content_Types].xml':('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            f'<Default Extension="png" ContentType="image/png"/><Default Extension="xml" ContentType="application/xml"/>{types}</Types>'),
        '_rels/.rels': rels(('doc','officeDocument','ppt/presentation.xml',False)),
        'ppt/_rels/presentation.xml.rels':rels(('M','slideMaster',master,False), *[(key,'slide',path,False) for key,path in slides.items()]),
        'ppt/presentation.xml':(f'<p:presentation {ns}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="M"/></p:sldMasterIdLst>'
            f'<p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="{width}" cy="6858000"/>'
            '<p:notesSz cx="6858000" cy="9144000"/></p:presentation>'),
        'ppt/'+master:(f'<p:sldMaster {ns}><p:cSld>{TREE}</p:spTree></p:cSld>'
            f'{COLOR_MAP}'
            '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="L"/></p:sldLayoutIdLst></p:sldMaster>'),
        'ppt/slideMasters/_rels/slideMaster1.xml.rels':rels(('theme','theme','../theme/theme1.xml',False),('L','slideLayout','../'+layout,False)),
        'ppt/'+layout:f'<p:sldLayout {ns} type="blank"><p:cSld>{TREE}</p:spTree></p:cSld></p:sldLayout>',
        'ppt/slideLayouts/_rels/slideLayout1.xml.rels':rels(('M','slideMaster','../'+master,False)),
        'ppt/theme/theme1.xml':THEME,
    }


def slide_links(*links):
    return rels(('layout','slideLayout','../slideLayouts/slideLayout1.xml',False), *links)


def drawing_deck(name, content, png, extra=None, extra_types="", extra_rels=""):
    ns=f'xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"'
    links=slide_links(('pixel','image','../media/image1.png',False))
    write_fixture(name, {
        **(extra or {}),
        **blank_deck([1], extra_types=extra_types),
        'ppt/media/image1.png':png,
        'ppt/slides/slide1.xml':(f'<p:sld {ns}><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></p:bgPr></p:bg>'
                                 f'{TREE}{content}</p:spTree></p:cSld></p:sld>'),
        'ppt/slides/_rels/slide1.xml.rels':links.replace('</Relationships>',extra_rels+'</Relationships>')
    })


def media_turns():
    """Two charts and two nested reflections around asymmetric, readable glyphs."""
    poster=('<p:pic><p:nvPicPr><p:cNvPr id="2" name="Video"><a:hlinkClick r:id="" action="ppaction://media"/></p:cNvPr>'
            '<p:cNvPicPr/><p:nvPr><a:videoFile r:link="movie"/><p:extLst>'
            '<p:ext uri="{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}"><p14:media xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" r:embed="stream"/>'
            '</p:ext></p:extLst></p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="pixel"><a:alphaModFix amt="75000"/></a:blip>'
            '<a:srcRect l="25000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>'
            f'<p:spPr><a:xfrm rot="5400000" flipH="1">{frame((100,110,240,144))}</a:xfrm>'
            '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>')
    def label(i,x):
        letter = "F" if i==4 else "L"
        return (f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="Letter {i}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>'
                f'<p:spPr><a:xfrm>{frame((x,0,120,120))}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>'
                '<p:txBody><a:bodyPr wrap="none" anchor="ctr" lIns="0" rIns="0" tIns="0" bIns="0"/><a:p><a:pPr algn="ctr"/>'
                f'<a:r><a:rPr sz="5400" b="1"><a:solidFill><a:srgbClr val="000000"/></a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t>{letter}</a:t></a:r></a:p></p:txBody></p:sp>')
    def group(i,rect,flip,items):
        return (f'<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{i}" name="Letters {i}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
                f'<p:grpSpPr><a:xfrm {flip}="1">{frame(rect)}{frame((0,0,*rect[2:]),"ch")}</a:xfrm></p:grpSpPr>{items}</p:grpSp>')
    letters=group(3,(40,430,360,120),"flipH",label(4,0)+group(5,(240,0,120,120),"flipV",label(6,0)))
    chart=(f'<c:chartSpace xmlns:c="{C}" xmlns:a="{A}"><c:chart>'
           '<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr sz="2700"/><a:t>F</a:t></a:r></a:p></c:rich></c:tx></c:title>'
           '<c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>'
           '<c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Sales</c:v></c:tx><c:spPr><a:solidFill><a:srgbClr val="0070C0"/></a:solidFill></c:spPr>'
           '<c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strLit></c:cat>'
           '<c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>6</c:v></c:pt></c:numLit></c:val></c:ser>'
           '<c:axId val="11"/><c:axId val="12"/></c:barChart>'
           '<c:catAx><c:axId val="11"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="b"/><c:crossAx val="12"/></c:catAx>'
           '<c:valAx><c:axId val="12"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="l"/><c:crossAx val="11"/></c:valAx>'
           '</c:plotArea></c:chart></c:chartSpace>')
    def graphic(i,y,flip):
        return (f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{i}" name="Chart {i}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
                f'<p:xfrm {flip}>{frame((450,y,480,300))}</p:xfrm><a:graphic><a:graphicData uri="{C}"><c:chart xmlns:c="{C}" r:id="plot{i}"/>'
                '</a:graphicData></a:graphic></p:graphicFrame>')
    parts={'ppt/media/video.mp4':(HERE/'motion.mp4').read_bytes()}
    links=(f'<Relationship Id="movie" Type="{R}/video" Target="../media/video.mp4"/>'
           '<Relationship Id="stream" Type="http://schemas.microsoft.com/office/2007/relationships/media" Target="../media/video.mp4"/>')
    types='<Default Extension="mp4" ContentType="video/mp4"/>'
    for i in (7,8):
        parts[f'ppt/charts/chart{i}.xml']=chart
        types+=f'<Override PartName="/ppt/charts/chart{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>'
        links+=f'<Relationship Id="plot{i}" Type="{R}/chart" Target="../charts/chart{i}.xml"/>'
    drawing_deck("media-turns.pptx",poster+letters+graphic(7,25,'flipH="1"')+graphic(8,385,''),stripes_png(),parts,types,links)


def paint_limits():
    """Single bitmap, per-object modifiers, and independent overflow axes."""
    pictures=''
    for i,amounts in enumerate(((),(50000,),(0,),(200000,50000))):
        effects=''.join(f'<a:alphaModFix amt="{n}"/>' for n in amounts)
        pictures+=(f'<p:pic><p:nvPicPr><p:cNvPr id="{i+2}" name="Ramp {i}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>'
                   f'<p:blipFill><a:blip r:embed="pixel">{effects}</a:blip><a:stretch><a:fillRect/></a:stretch></p:blipFill>'
                   f'<p:spPr><a:xfrm>{frame((56+216*i,48,180,120))}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
                   '<a:ln><a:noFill/></a:ln></p:spPr></p:pic>')
    def paragraph(text,color):
        return ('<a:p><a:pPr><a:lnSpc><a:spcPts val="3600"/></a:lnSpc></a:pPr>'
                f'<a:r><a:rPr sz="2400" b="1"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill>'
                f'<a:latin typeface="Arial"/></a:rPr><a:t>{text}</a:t></a:r></a:p>')
    def box(i,rect,horizontal,vertical,content):
        return (f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="Box {i}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>'
                f'<p:spPr><a:xfrm>{frame(rect)}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
                '<a:noFill/><a:ln><a:noFill/></a:ln></p:spPr><p:txBody>'
                f'<a:bodyPr wrap="none" anchor="t" horzOverflow="{horizontal}" vertOverflow="{vertical}" '
                'lIns="0" rIns="0" tIns="0" bIns="0"><a:noAutofit/></a:bodyPr>'
                f'<a:lstStyle/>{content}</p:txBody></p:sp>')
    text=''
    for i,mode in enumerate(('clip','overflow')):
        text+=box(6+i,(60+i*460,240,96,58),mode,'overflow',paragraph('MMMMMMMMMM','203C90'))
    for i,mode in enumerate(('clip','overflow')):
        text+=box(8+i,(60+i*460,420,260,50),'overflow',mode,paragraph('FIRST','203C90')+paragraph('LOWER','A51533'))
    # Only the fourth box fits. The second has room for part of a line,
    # the third wraps inside a single run. Enlarging the boxes reveals the rest.
    first=paragraph('FIRST','203C90')
    lower=paragraph('LOWER','A51533')
    second=lower.replace('3600','3000').replace('</a:pPr>','<a:spcBef><a:spcPts val="600"/></a:spcBef></a:pPr>')
    for i,(body,height) in enumerate(((first+lower,50),(first+second,80),
                                      (paragraph('FIRST LOWER','203C90'),50),(first,48))):
        sample=box(10+i,(36+232*i,556,176,height),'overflow','ellipsis',body)
        text+=sample.replace('wrap="none"','wrap="square"') if i==2 else sample
    drawing_deck('paint-limits.pptx',pictures+text,stripes_png(rgba=True))


def drawing_rect(i,box,color,deg=0,alpha=100000):
    opacity = f'<a:alpha val="{alpha}"/>' if alpha != 100000 else ''
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="{color}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>'
            f'<p:spPr><a:xfrm rot="{deg*60000}">{frame(box)}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
            f'<a:solidFill><a:srgbClr val="{color}">{opacity}</a:srgbClr></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>')


def drawing_group(i,box,coords,attrs,items):
    return (f'<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{i}" name="Group {i}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
            f'<p:grpSpPr><a:xfrm {attrs}>{frame(box)}{frame(coords,"ch")}</a:xfrm></p:grpSpPr>{items}</p:grpSp>')


def nested_geometry(bands=False):
    """Group children live in distinct coordinate spaces. All lengths here are CSS pixels."""
    pic=('<p:pic><p:nvPicPr><p:cNvPr id="5" name="Stripes" descr="Stripes"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>'
         '<p:blipFill><a:blip r:embed="pixel"/><a:srcRect l="25000" r="25000"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>'
         f'<p:spPr><a:xfrm flipH="1">{frame((35,20,25,20))}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
         '<a:ln><a:noFill/></a:ln></p:spPr></p:pic>')
    inner=drawing_group(3,(30,40,120,80),(5,10,60,40),'rot="5400000" flipV="1"',drawing_rect(4,(10,15,20,20),'E03245')+pic)
    outer=drawing_group(2,(160,80,480,360),(10,20,240,120),'rot="5400000" flipH="1"',inner+drawing_rect(6,(180,60,40,30),'009688',90))
    cover=drawing_rect(7,(500,360,120,80),'7030A0',alpha=50000)
    tilted=drawing_group(8,(680,120,180,150),(20,30,90,75),'rot="1800000" flipV="1"',drawing_rect(9,(30,40,50,20),'E68522',15))
    # Four owners in a 3 x 3 grid. The top-left merge spans both axes.
    def cell(attrs,text,color):
        lines=''.join(f'<a:ln{side}><a:noFill/></a:ln{side}>' for side in 'LRTB')
        run=f'<a:r><a:rPr sz="1400"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>{text}</a:t></a:r>' if text else ''
        return (f'<a:tc {attrs}><a:txBody><a:bodyPr/><a:lstStyle/><a:p>{run}</a:p></a:txBody>'
                f'<a:tcPr anchor="ctr" marL="95250" marR="95250" marT="0" marB="0">{lines}'
                f'<a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:tcPr></a:tc>')
    blue, gold, mint, rose='8CC8F0','FFCA52','ABDBAD','EF8C85'
    rows = [
        (50, [cell('gridSpan="2" rowSpan="2"','Merged',blue),cell('rowSpan="2" hMerge="1"','',blue),cell('rowSpan="2"','Tall',gold)]),
        (70, [cell('gridSpan="2" vMerge="1"','',blue),cell('hMerge="1" vMerge="1"','',blue),cell('vMerge="1"','',gold)]),
        (60, [cell('gridSpan="2"','Wide',mint),cell('hMerge="1"','',mint),cell('','End',rose)]),
    ]
    widths=(160,260,180)
    if not bands:
        # Visible row/column keys keep every grid line meaningful outside the merges.
        widths+= (100,)
        for i, (_,cells) in enumerate(rows,1):
            cells.append(cell('',f'R{i}','E2E8F0'))
        rows.append((40,[cell('',text,'E2E8F0') for text in ('C1','C2','C3','Key')]))
    grid=''.join(f'<a:gridCol w="{width*9525}"/>' for width in widths)
    body=''.join(f'<a:tr h="{height*9525}">{"".join(cells)}</a:tr>' for height,cells in rows)
    table=('<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="10" name="Merged grid"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
           f'<p:xfrm>{frame((120,480,sum(widths),sum(h for h,_ in rows)))}</p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
           f'<a:tbl><a:tblPr/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>')
    drawing_deck('merged-bands.pptx' if bands else 'nested-geometry.pptx',outer+cover+tilted+table,stripes_png())


def page_inheritance():
    """Two slides in relationship order, a real section list and an orphan."""
    ns = f'xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"'
    def bg(value):
        return f'<p:bg><p:bgPr><a:solidFill><a:srgbClr val="{value}"/></a:solidFill></p:bgPr></p:bg>'
    def tree(shapes, background=''):
        return f'<p:cSld>{background}{TREE}{shapes}</p:spTree></p:cSld>'
    def slot(i, ph, text='', geometry='', body='', styles='', paragraph='', run=''):
        return (f'<p:sp><p:nvSpPr><p:cNvPr id="{i}" name="Slot {i}"/><p:cNvSpPr/><p:nvPr><p:ph {ph}/>'
                f'</p:nvPr></p:nvSpPr><p:spPr>{geometry}</p:spPr><p:txBody><a:bodyPr {body}/>'
                f'<a:lstStyle>{styles}</a:lstStyle><a:p>{paragraph}<a:r><a:rPr {run}/><a:t>{text}</a:t></a:r></a:p>'
                '</p:txBody></p:sp>')
    def level(n, attrs, properties='', align=''):
        return f'<a:lvl{n}pPr {align}><a:defRPr {attrs}>{properties}</a:defRPr></a:lvl{n}pPr>'
    title = slot(2,'type="title"',geometry=xfrm(70,50,550,90),body='lIns="95250" anchor="ctr"')
    body = slot(3,'type="body" idx="1"',geometry=xfrm(80,220,520,200),body='lIns="114300"')
    title_style = level(1, 'sz="3000" b="1"', '<a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:latin typeface="+mj-lt"/>','algn="ctr"')
    body_style = level(1,'sz="2800"') + level(2,'sz="1700" i="1"','<a:latin typeface="+mn-lt"/>','algn="r"')
    layouts = ''.join(f'<p:sldLayoutId id="{2147483648+i}" r:id="L{i}"/>' for i in (1,2))
    master = (f'<p:sldMaster {ns}>{tree(title+body,bg("FCFAF2"))}'
              f'{COLOR_MAP}'
              f'<p:sldLayoutIdLst>{layouts}</p:sldLayoutIdLst><p:txStyles><p:titleStyle>{title_style}</p:titleStyle>'
              f'<p:bodyStyle>{body_style}</p:bodyStyle><p:otherStyle/></p:txStyles></p:sldMaster>')
    head = slot(2,'type="title" idx="0"',styles=level(1,'sz="3600"'),body='tIns="76200"')
    second = slot(3,'type="obj" idx="7"',styles=level(2,'b="1"'),body='anchor="b"')
    master_path='slideMasters/slideMaster1.xml'
    parts = {
        '_rels/.rels': rels(('doc','officeDocument','ppt/presentation.xml',False)),
        'ppt/_rels/presentation.xml.rels': rels(('unused','slide','slides/slide3.xml',False),('B','slide','slides/slide1.xml',False),
                                                ('A','slide','slides/slide2.xml',False),('M','slideMaster',master_path,False),
                                                ('N','notesMaster','notesMasters/notesMaster1.xml',False)),
        'ppt/'+master_path:master,
        'ppt/slideMasters/_rels/slideMaster1.xml.rels':rels(('theme','theme','../theme/theme1.xml',False),
                    *[(f'L{i}','slideLayout',f'../slideLayouts/slideLayout{i}.xml',False) for i in (1,2)]),
        'ppt/theme/theme1.xml':THEME,
        'ppt/slideLayouts/slideLayout1.xml':f'<p:sldLayout {ns} type="titleOnly">{tree(head)}</p:sldLayout>',
        'ppt/slideLayouts/slideLayout2.xml':f'<p:sldLayout {ns} type="obj">{tree(head+second,bg("E0EFFA"))}</p:sldLayout>',
    }
    for i in (1,2):
        parts[f'ppt/slideLayouts/_rels/slideLayout{i}.xml.rels']=rels(('master','slideMaster','../'+master_path,False))
    alpha=slot(2,'idx="0"','Alpha')
    beta=slot(2,'idx="0"','Beta',geometry=xfrm(110,65,530,90),body='lIns="190500"',run='b="0" sz="2400"')
    beta=beta.replace('<a:rPr b="0" sz="2400"/>','<a:rPr b="0" sz="2400"><a:solidFill><a:srgbClr val="A02050"/></a:solidFill></a:rPr>')
    detail=slot(3,'idx="7"','Detail',paragraph='<a:pPr lvl="1"/>')
    note_ph = 'type="body" idx="1"'
    preview = slot(2,'type="sldImg"',geometry=xfrm(72,72,576,384))
    note_box = xfrm(72,480,576,408)
    parts['ppt/notesMasters/notesMaster1.xml'] = (f'<p:notesMaster {ns}>'
        f'{tree(preview+slot(3,note_ph,geometry=note_box))}{COLOR_MAP}</p:notesMaster>')
    parts['ppt/notesMasters/_rels/notesMaster1.xml.rels'] = rels(('theme','theme','../theme/theme1.xml',False))
    for i,(content,layout) in enumerate([(beta+detail,2),(alpha,1),(slot(2,'idx="0"','Orphan'),1)],1):
        parts[f'ppt/slides/slide{i}.xml']=f'<p:sld {ns}>{tree(content)}</p:sld>'
        parts[f'ppt/slides/_rels/slide{i}.xml.rels']=rels(
            ('layout','slideLayout',f'../slideLayouts/slideLayout{layout}.xml',False),
            *([('notes','notesSlide',f'../notesSlides/notesSlide{i}.xml',False)] if i<3 else []))
        if i<3:
            label = 'Beta' if i==1 else 'Alpha'
            content = slot(3,note_ph,label+' notes',geometry=note_box).replace('</p:txBody>',
                '<a:p><a:r><a:t>Second line</a:t></a:r></a:p></p:txBody>')
            number = slot(4,'type="sldNum" idx="2"',str(i))
            parts[f'ppt/notesSlides/notesSlide{i}.xml'] = f'<p:notes {ns}>{tree(preview+content+number)}</p:notes>'
            parts[f'ppt/notesSlides/_rels/notesSlide{i}.xml.rels']=rels(('page','slide',f'../slides/slide{i}.xml',False),
                ('master','notesMaster','../notesMasters/notesMaster1.xml',False))
    mime='application/vnd.openxmlformats-officedocument.'
    types='<Override PartName="/ppt/theme/theme1.xml" ContentType="'+mime+'theme+xml"/>'
    for kind,paths in [('presentation.main',['presentation.xml']),('slideMaster',[master_path]),
                       ('notesMaster',['notesMasters/notesMaster1.xml']),
                       ('notesSlide',[f'notesSlides/notesSlide{i}.xml' for i in (1,2)]),
                       ('slideLayout',[f'slideLayouts/slideLayout{i}.xml' for i in (1,2)]),
                       ('slide',[f'slides/slide{i}.xml' for i in (1,2,3)])]:
        types+=''.join(f'<Override PartName="/ppt/{path}" ContentType="{mime}presentationml.{kind}+xml"/>' for path in paths)
    parts['[Content_Types].xml']=('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        f'<Default Extension="xml" ContentType="application/xml"/>{types}</Types>')
    for label,w,h in [('standard',960,720),('portrait',720,960)]:
        parts['ppt/presentation.xml']=(f'<p:presentation {ns} xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">'
            '<p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="M"/></p:sldMasterIdLst>'
            '<p:notesMasterIdLst><p:notesMasterId r:id="N"/></p:notesMasterIdLst>'
            '<p:sldIdLst><p:sldId id="913" r:id="A"/><p:sldId id="280" r:id="B"/></p:sldIdLst>'
            f'<p:sldSz cx="{w*9525}" cy="{h*9525}" type="custom"/><p:notesSz cx="6858000" cy="9144000"/>'
            '<p:extLst><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}"><p14:sectionLst>'
            '<p14:section name="Main" id="{2D997534-BA17-4056-9338-9F399BE79A87}"><p14:sldIdLst>'
            '<p14:sldId id="913"/></p14:sldIdLst></p14:section>'
            '<p14:section name="Q&amp;A" id="{5917E92E-DA28-44D0-B8C0-955D11094FBE}"><p14:sldIdLst/></p14:section>'
            '<p14:section name="Details" id="{53637D31-26D0-4C22-9897-9AE505DE125F}"><p14:sldIdLst>'
            '<p14:sldId id="280"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>')
        if label == 'portrait':
            # Two identical layouts must retain distinct identities even if unused.
            parts['ppt/presentation.xml'] = parts['ppt/presentation.xml'].replace(
                '</p:sldMasterIdLst>', '<p:sldMasterId id="2147483664" r:id="Alt"/></p:sldMasterIdLst>')
            parts['ppt/_rels/presentation.xml.rels'] = parts['ppt/_rels/presentation.xml.rels'].replace(
                '</Relationships>', f'<Relationship Id="Alt" Type="{R}/slideMaster" Target="slideMasters/alt.xml"/></Relationships>')
            alt = master.replace('<p:cSld>', '<p:cSld name="Alternate">').replace(
                xfrm(70,50,550,90), xfrm(125,50,550,90)).replace('2147483649','2147483665').replace('2147483650','2147483666')
            parts['ppt/slideMasters/alt.xml'] = alt
            parts['ppt/slideMasters/_rels/alt.xml.rels'] = rels(('theme','theme','../theme/alt.xml',False),
                *[(f'L{i}','slideLayout',f'../slideLayouts/alt{i}.xml',False) for i in (1,2)])
            parts['ppt/theme/alt.xml'] = THEME.replace('CC5500', 'CD218D')
            extra = f'<Override PartName="/ppt/theme/alt.xml" ContentType="{mime}theme+xml"/>'
            extra += f'<Override PartName="/ppt/slideMasters/alt.xml" ContentType="{mime}presentationml.slideMaster+xml"/>'
            for i in (1,2):
                parts[f'ppt/slideLayouts/alt{i}.xml'] = parts['ppt/slideLayouts/slideLayout2.xml'].replace(
                    '<p:cSld>', '<p:cSld name="Detail &amp; chart">')
                parts[f'ppt/slideLayouts/_rels/alt{i}.xml.rels'] = rels(('back','slideMaster','../slideMasters/alt.xml',False))
                extra += f'<Override PartName="/ppt/slideLayouts/alt{i}.xml" ContentType="{mime}presentationml.slideLayout+xml"/>'
            parts['[Content_Types].xml'] = parts['[Content_Types].xml'].replace('</Types>',extra+'</Types>')
            def stripe(path, x, color):
                shape = (f'<p:sp><p:nvSpPr><p:cNvPr id="9" name="Stripe"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>'
                         f'<p:spPr>{xfrm(x,620,160,40)}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
                         f'<a:solidFill><a:srgbClr val="{color}"/></a:solidFill></p:spPr></p:sp>')
                parts[path] = parts[path].replace('</p:spTree>',shape+'</p:spTree>')
            stripe('ppt/'+master_path, 40, '127DA8')
            stripe('ppt/slideLayouts/slideLayout2.xml', 120, 'CD653B')
            stripe('ppt/slideMasters/alt.xml', 360, '884F9D')
            # Layout-local group. Reflection, scale and child rotation map
            # (x,y) to (400+2*y,730+2*x) on the page.
            inner = drawing_group(11,(20,30,60,60),(5,10,60,60),'rot="5400000"',
                                  drawing_rect(12,(10,15,20,10),'25934E') +
                                  drawing_rect(13,(40,45,20,15),'7139BB'))
            badge = drawing_group(10,(320,720,240,160),(10,20,120,80),'flipH="1"',inner)
            path = 'ppt/slideLayouts/slideLayout2.xml'
            parts[path] = parts[path].replace('</p:spTree>',badge+'</p:spTree>')
            parts['ppt/slideLayouts/alt2.xml'] = parts['ppt/slideLayouts/alt2.xml'].replace(
                '<p:sldLayout ', '<p:sldLayout showMasterSp="0" ')
        write_fixture(f'pages-{label}.pptx',parts)


def title_slide(title, picture=""):
    return (
        f'<p:sld xmlns:p="{P}" xmlns:a="{A}"><p:cSld>{TREE}<p:sp><p:nvSpPr>'
        '<p:cNvPr id="2" name="Introduction"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>'
        f'<p:spPr>{xfrm(80,60,1100,80)}</p:spPr><p:txBody><a:bodyPr/><a:p>'
        f'<a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>'
        f'{picture}</p:spTree></p:cSld></p:sld>')


def slide_order():
    # A real picture shape with no bitmap. The importer must disclose the loss.
    picture = ('<p:pic><p:nvPicPr><p:cNvPr id="3" name="Empty picture"/>'
               '<p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:stretch><a:fillRect/>'
               '</a:stretch></p:blipFill><p:spPr/></p:pic>')
    orphan = ('<Override PartName="/ppt/slides/slide3.xml" ContentType="application/'
              'vnd.openxmlformats-officedocument.presentationml.slide+xml"/>')
    parts = blank_deck([2, 1], extra_types=orphan)
    for i, title in enumerate(("First file, second slide", "Second file, first slide", "Orphan"), 1):
        parts[f"ppt/slides/slide{i}.xml"] = title_slide(title, picture)
        parts[f"ppt/slides/_rels/slide{i}.xml.rels"] = slide_links()
    write_fixture("external-slide-order.pptx", parts)


def pptx_reordered():
    """Put an independently authored plain slide before the rich slide1."""
    with ZipFile(HERE / 'external-rich.pptx') as source:
        parts = {name: source.read(name) for name in source.namelist()}
    assert not any(name.startswith('customXml/') for name in parts)
    edits = {
        'ppt/presentation.xml': ('<p:sldIdLst>', '<p:sldIdLst><p:sldId id="257" r:id="leading"/>'),
        'ppt/_rels/presentation.xml.rels': ('</Relationships>', f'<Relationship Id="leading" Type="{R}/slide" Target="slides/slide2.xml"/></Relationships>'),
        '[Content_Types].xml': ('</Types>', '<Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>'),
    }
    for name, (needle, replacement) in edits.items():
        xml = parts[name].decode('utf-8')
        assert xml.count(needle) == 1
        parts[name] = xml.replace(needle, replacement).encode('utf-8')
    parts["ppt/slides/slide2.xml"] = title_slide("Second file, first slide")
    parts["ppt/slides/_rels/slide2.xml.rels"] = slide_links()
    write_fixture("external-rich-reordered.pptx", parts)


if __name__ == '__main__':
    xlsx()
    print_settings()
    scoped_names()
    visibility()
    filtered_rows()
    ranked_rows()
    grouped_dates()
    colored_rows()
    rich_colors()
    functions()
    formula_errors()
    array_formulas()
    drawing_areas()
    filtered_pivots()
    linked_series()
    scatter_axes()
    embedded_formulas()
    label_positions()
    pptx()
    motion_offsets()
    slide_order()
    pptx_reordered()
    page_inheritance()
    nested_geometry()
    nested_geometry(bands=True)
    paint_limits()
    media_turns()
