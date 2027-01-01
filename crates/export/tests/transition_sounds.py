"""Check slide-local transition sound actions and the actual shared PCM payload."""
import hashlib
import io
import posixpath
from xml.etree import ElementTree as ET
import wave
from zipfile import ZipFile

P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
SOURCE = "transition-sounds.pptx"
EDITED = "transition-sounds-edited.pptx"
LABEL = "Signal & 检查"


def unpack(path):
    with ZipFile(path) as z:
        parts = {name: z.read(name) for name in z.namelist()}
        assert len(parts) == len(z.namelist())
        return parts


def check(parts, edited, *, consumer=False, browser=False):
    types = ET.fromstring(parts["[Content_Types].xml"])
    defaults = {n.get("Extension"):n.get("ContentType") for n in types if n.get("Extension")}
    overrides = {n.get("PartName"):n.get("ContentType") for n in types if n.get("PartName")}
    media = {n for n in parts if n.lower().endswith(".wav")}
    assert len(media) == 1
    path, = media
    assert overrides.get("/"+path, defaults.get("wav")) in ("audio/wav","audio/x-wav")
    with wave.open(io.BytesIO(parts[path])) as wav:
        assert (wav.getnchannels(), wav.getsampwidth(), wav.getframerate(), wav.getnframes()) == (1,2,8000,1600)
        assert wav.readframes(1600) == bytes(800) + bytes.fromhex("0010")*16 + bytes.fromhex("00f0")*16 + bytes(2336)
    differences = []
    for i in range(1,5):
        slide = ET.fromstring(parts[f"ppt/slides/slide{i}.xml"])
        rels = ET.fromstring(parts[f"ppt/slides/_rels/slide{i}.xml.rels"])
        links = [r for r in rels if r.get("Type") == R+"/audio"]
        actions = slide.findall(".//"+P+"sndAc")
        if i == 2:
            assert not actions and not links
            continue
        transitions = slide.findall(P+"transition")
        assert len(transitions) == 1
        t = transitions[0]
        expected = "4500" if edited and i == 1 else "3000"
        if consumer and expected == "4500" and t.get("advTm") == "4000":
            differences.append("advance-4500-to-4000")
        else:
            assert t.get("advTm") == expected
        assert t.find(P+"fade") is not None
        if i == 3 and consumer and not actions:
            assert not links
            differences.append("stop")
            continue
        assert len(actions) == 1 and len(actions[0]) == 1 and t.find(P+"sndAc") is actions[0]
        command = actions[0][0]
        if i == 3:
            assert not links and command.tag == P+"endSnd" and len(command) == 0
            continue
        assert command.tag == P+"stSnd" and len(command) == 1
        loop = command.get("loop", "0")
        assert loop in ("1","0","true","false")
        looping = loop in ("1","true")
        if consumer and i == 1 and not looping:
            differences.append("loop")
        else:
            assert looping == (i == 1 and not browser)
        sound = command[0]
        assert sound.tag == P+"snd" and len(links) == 1
        assert sound.get("{"+R+"}embed") == links[0].get("Id") and links[0].get("Id")
        assert links[0].get("TargetMode", "Internal") == "Internal"
        assert posixpath.normpath(posixpath.join("ppt/slides",links[0].get("Target"))).lstrip("/") == path
        if consumer and sound.get("name") != LABEL:
            differences.append(f"name-{i}")
        else:
            assert sound.get("name") == LABEL
    return dict(wave_sha256=hashlib.sha256(parts[path]).hexdigest(), differences=differences)
