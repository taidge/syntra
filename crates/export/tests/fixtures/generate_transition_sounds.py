"""Independent four-page presentation with one shared WAV and two sound actions."""
from io import BytesIO
from pathlib import Path
import wave
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from lxml import etree as ET
from pptx import Presentation

P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NAME = "Signal & 检查"


def build():
    # A short PCM test pulse, not a song or recording.
    signal = BytesIO()
    with wave.open(signal, "wb") as clip:
        clip.setparams((1, 2, 8000, 0, "NONE", ""))
        clip.writeframes(b"\x00\x00"*400 + b"\x00\x10"*16 + b"\x00\xf0"*16 + b"\x00\x00"*1168)
    deck = Presentation()
    for title in ("Loop", "Continue", "Stop", "Play once"):
        deck.slides.add_slide(deck.slide_layouts[5]).shapes.title.text = title
    buf = BytesIO()
    deck.save(buf)
    with ZipFile(buf) as z:
        parts = {n:z.read(n) for n in z.namelist()}
    types = ET.fromstring(parts["[Content_Types].xml"])
    ET.SubElement(types, "{%s}Override" % ET.QName(types).namespace,
                  PartName="/ppt/media/pulse.wav", ContentType="audio/wav")
    parts["[Content_Types].xml"] = ET.tostring(types)
    parts["ppt/media/pulse.wav"] = signal.getvalue()
    for index in (1,3,4):
        path = f"ppt/slides/slide{index}.xml"
        root = ET.fromstring(parts[path])
        trans = ET.SubElement(root, P+"transition", advTm="3000")
        ET.SubElement(trans, P+"fade")
        action = ET.SubElement(trans, P+"sndAc")
        if index == 3:
            ET.SubElement(action, P+"endSnd")
        else:
            key = f"pulse{index}"
            start = ET.SubElement(action, P+"stSnd")
            if index == 1:
                start.set("loop", "1")
            audio = ET.SubElement(start, P+"snd", name=NAME)
            audio.set("{%s}embed" % R, key)
            relpath = f"ppt/slides/_rels/slide{index}.xml.rels"
            rels = ET.fromstring(parts[relpath])
            ET.SubElement(rels, rels[0].tag, Id=key, Type=R+"/audio", Target="../media/pulse.wav")
            parts[relpath] = ET.tostring(rels)
        parts[path] = ET.tostring(root, encoding="utf-8")
    with ZipFile(Path(__file__).with_name("transition-sounds.pptx"),"w") as dest:
        for name, data in parts.items():
            item = ZipInfo(name)
            item.create_system = 0
            dest.writestr(item, data, compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    build()
