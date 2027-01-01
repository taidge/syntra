"""Read actual Writer text portions and print with the same open document."""
from writer_downloads import observe_downloads


def read_portions(doc, _action, step):
    paragraphs, layout = [], []
    blocks = doc.Text.createEnumeration()
    while blocks.hasMoreElements():
        step("paragraph", paragraph=len(paragraphs)+1)
        p = blocks.nextElement()
        layout.append(dict(mode=p.WritingMode, align=p.ParaAdjust,
                           left=p.ParaLeftMargin, right=p.ParaRightMargin, first=p.ParaFirstLineIndent))
        portions = p.createEnumeration()
        runs = []
        while portions.hasMoreElements():
            step("portion", paragraph=len(paragraphs)+1, portion=len(runs)+1)
            r = portions.nextElement()
            runs.append(dict(text=r.String, latin=r.CharFontName, east=r.CharFontNameAsian,
                             complex=r.CharFontNameComplex, size=r.CharHeight,
                             east_size=r.CharHeightAsian, complex_size=r.CharHeightComplex))
        paragraphs.append(runs)
    return dict(paragraphs=paragraphs, layout=layout)


def observe(path, directory, load, option, version):
    observe_downloads(path, directory, load, option, version, "fonts", __file__, read_portions)
