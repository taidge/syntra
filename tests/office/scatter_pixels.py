"""Measure scatter markers in editor bitmaps and independent PDF renderings."""
from functools import lru_cache
import re


@lru_cache(maxsize=32)
def scatter_pixels(data, pdf):
    """Read actual marker centers independently of the SVG and workbook."""
    import pymupdf
    if pdf:
        with pymupdf.open(stream=data, filetype="pdf") as doc:
            raster = doc[0].get_pixmap(matrix=pymupdf.Matrix(2,2))
    else:
        raster = pymupdf.Pixmap(data)
    assert raster.n in (3,4)
    pixels = raster.samples
    def centers(rgb, count):
        # Look for solid cores, ignoring partially covered antialiased edges.
        pattern = b"".join(bytes((91, v-3, 45, v+3, 93)) for v in rgb)
        rows = {}
        for match in re.finditer(pattern, pixels):
            i, extra = divmod(match.start(), raster.n)
            if not extra:
                y, x = divmod(i, raster.width)
                rows.setdefault(y, []).append(x)
        groups = []
        for y in sorted(rows):
            if not groups or y > groups[-1][-1][1]+1:
                groups.append([])
            groups[-1].extend((x,y) for x in rows[y])
        assert len(groups) == count, (rgb, list(rows))
        points = []
        for group in reversed(groups):
            x, y = zip(*group)
            assert len(group) >= 4 and max(x)-min(x) <= 20 and max(y)-min(y) <= 20
            points.append((sum(x)/len(x),sum(y)/len(y)))
        return points
    return centers((51,102,153),3) + centers((217,119,6),2)


def check_positions(pts, name, x):
    (x0,y0), _, (x2,y2), *_ = pts
    sx, sy = (x2-x0)/8, (y2-y0)/6
    assert sx < -5 and sy < -5, (name,pts)
    for (u,v),(dx,dy) in zip(pts,[(0,0),(4,3),(8,6),(x+2,2),(2,4)],strict=True):
        assert abs(u-x0-dx*sx) < 2 and abs(v-y0-dy*sy) < 2, (name,pts,x)
