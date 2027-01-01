"""Generate Writer integer rules and independent labels with LibreOffice ICU 78."""
import argparse
import ctypes as c
from functools import cache
from hashlib import sha256
from itertools import chain
import json
import os
from pathlib import Path
import re
from xml.etree import ElementTree

import ordinal_rules

# Unicode CLDR release-49/common/rbnf. Pin each source before compiling
# it into ICU rules. Only the ordinal group can inherit the root pattern.
CLDR = {
    "ba": "e17f53e2495bab7ce2823181c0fd95b2585811db079f621494a39c1e525eacb4",
    "bn": "d43d41a479536aa485e7e78df0138004159fa676c27a9ac81a2237d802ea0a1b",
    "cs": "893c7b91261932d236ea202b4d6415556262975043da03c7a0b5c144284555d4",
    "cv": "9ff2da3ecae01507e16ca5e016c929a74d2841fd51de20249db31e0ea3121a55",
    "kn": "44db241a9a23f8497b628c765f00ca8e2a29a1896b78f71b47b70f6f23c90532",
    "ml": "6febe6528076a7c57ea7882e88665ae6b244684a92f5b42f8a10a40e89be2a79",
    "mr": "78fb9e745590394f35c0a73dc5d78c0f93122df8947b80bf94879a480d580217",
    "mt": "da2884b7988d503ad93bec717423b579f1aa975ac0dd2f3f4197fc5973407f51",
    "or": "aa993439337b55c36ca59c33bc9e970c43b8610cce72bbc3672717309a3e1a61",
    "pa": "db8ecf6d7b0ac3098941a221f3515c242437b9886518c28d3a0e2a76bafd7e14",
    "ro": "964ad16e44a2453bdd772fcc93492e337694d87e8bbe747f51a8de4157c69b3f",
    "root": "43fcb8dab6f1afa8c59be9eb6be9b6df0da45dc5cc91f6a3710cf2631e01ed2e",
    "sk": "d72451fb2c49ebb3c739047574b9e4e8cb0461dd4c7815dfe1d43b002e77cd8e",
    "sl": "6a27766cdd8292843719ecc50a0318f65177515f68caae0b0627bea39fd38df8",
    "te": "0f7c31e18950db4a83f42175eb8022ac0a1e8e91f3df9f8f7229157128607743",
    "uk": "84a811cd54adbb6592917b93431d9d5267651ce9446dcee222c47980769b230a",
    "ur": "4b1d547e83604ac5ac740729f548d22056407e5c6a215c3f9f9db3b51a4d7479"
}
SPELL, DIGITS = 5, 6


class ICU:
    def __init__(self, program, source):
        self.directory = source
        with os.add_dll_directory(str(program.resolve())):
            lib = c.CDLL(str(program.resolve() / "icuin78.dll"))
            common = c.CDLL(str(program.resolve() / "icuuc78.dll"))

        ptr, i32, text = c.c_void_p, c.c_int32, c.c_wchar_p

        def bind(name, result, *params):
            f = getattr(lib, f"unum_{name}_78")
            f.restype, f.argtypes = result, params
            return f

        self.maximize = common.uloc_addLikelySubtags_78
        self.maximize.restype = i32
        self.maximize.argtypes = [c.c_char_p, c.c_char_p, i32, ptr]
        self.trans_open = lib.utrans_openU_78
        self.trans_open.restype = ptr
        self.trans_open.argtypes = [text, i32, i32, text, i32, ptr, ptr]
        self.trans_apply = lib.utrans_transUChars_78
        self.trans_apply.restype = None
        self.trans_apply.argtypes = [ptr, text, ptr, i32, i32, ptr, ptr]
        self.trans_close = lib.utrans_close_78
        self.trans_close.restype = None
        self.trans_close.argtypes = [ptr]
        self.create = bind("open", ptr, i32, text, i32, c.c_char_p, ptr, ptr)
        self.select = bind("setTextAttribute", None, ptr, i32, text, i32, ptr)
        self.get = bind("getTextAttribute", i32, ptr, i32, text, i32, ptr)
        self.render = bind("formatInt64", i32, ptr, c.c_int64, text, i32, ptr, ptr)
        self.pattern = bind("toPattern", i32, ptr, c.c_byte, text, i32, ptr)
        self.actual = bind("getLocaleByType", c.c_char_p, ptr, i32, ptr)
        self.close = bind("close", None, ptr)
        available = bind("getAvailable", c.c_char_p, i32)
        self.locales = [available(i).decode() for i in range(bind("countAvailable", i32)())]
        self.out = c.create_unicode_buffer(524288)

    @staticmethod
    def call(fn, *params):
        status = c.c_int32()
        result = fn(*params, c.byref(status))
        if status.value > 0:
            raise RuntimeError(fn.__name__, status.value)
        return result

    def regional_rule(self, tag, available):
        # ICU resolves omitted scripts independently of the generated CLDR match.
        if tag in available:
            return tag
        lang, *parts = tag.split("_")
        region = next((p for p in parts if len(p) in (2, 3)), None)
        buf = c.create_string_buffer(256)

        def script_key(locale):
            self.call(self.maximize, locale.encode(), buf, len(buf))
            return buf.value.decode().rpartition("_")[0]

        script = script_key(tag)
        if region and f"{script}_{region}" in available:
            return f"{script}_{region}"
        if script in available:
            return script
        if script != script_key(lang):
            return None
        if region and f"{lang}_{region}" in available:
            return f"{lang}_{region}"
        return lang

    def latin_hindi(self, texts):
        # ICU counts UTF-16 code units, including the input range to replace.
        handle = self.call(self.trans_open, "Devanagari-Latin", -1, 0, None, 0, None)
        try:
            for value in texts:
                length = c.c_int32(len(value.encode("utf-16-le")) // 2)
                end = c.c_int32(length.value)
                buf = c.create_unicode_buffer(value, 8 * length.value + 1)
                self.call(self.trans_apply, handle, buf, c.byref(length), len(buf), 0, c.byref(end))
                if re.search(r"[\u0900-\u097f]", buf.value):
                    raise ValueError(f"unconverted Devanagari in {buf.value!r}")
                yield buf.value
        finally:
            self.trans_close(handle)

    @cache
    def xml(self, lang):
        if not self.directory:
            raise ValueError(f"{lang} requires --rules pointing to CLDR 49 common/rbnf")
        raw = (self.directory / f"{lang}.xml").read_bytes()
        if sha256(raw).hexdigest() != CLDR[lang]:
            raise ValueError(f"expected unmodified CLDR 49 {lang}.xml")
        return ElementTree.fromstring(raw)

    @cache
    def local_rule(self, tag, style):
        if tag.split("_")[:2] == ["ff", "Adlm"]:
            if style == DIGITS:
                return self.source("ff", DIGITS)[1]
            return ordinal_rules.adlam(groups(self.source("ff", SPELL)[1]))
        rules = ordinal_rules.LOCAL_BOOKS if style == SPELL else ordinal_rules.LOCAL_DIGITS
        rule = rules.get(tag) or rules.get(tag.rpartition("_")[0]) or rules.get(tag.split("_")[0])
        return rule(tag) if rule else None

    def open(self, tag, style):
        locale = tag.encode()
        lang = tag.split("_")[0]
        if tag.startswith("az_Arab"):
            # CLDR 49 az_Arab uses arabext. ICU 78 otherwise picks host digits.
            locale += b"@numbers=arabext"
        if lang == "ky":
            # Keep Kyrgyz decimal symbols across scripts absent from ICU.
            locale = b"ky"
        if pattern := self.local_rule(tag, style):
            return self.call(self.create, 9, pattern, -1, locale, None)
        if lang == "bs":
            # Both scripts use the same numeric indicators and separators.
            locale = b"bs"
        if lang in CLDR:
            group = "SpelloutRules" if style == SPELL else "OrdinalRules"
            path = f'.//rulesetGrouping[@type="{group}"]/rbnfRules'
            pattern = self.xml(lang).findtext(path)
            if not pattern and style == DIGITS:
                pattern = self.xml("root").findtext(path)
            if not pattern:
                raise ValueError((tag, group))
            if lang == "pa" and style == SPELL:
                # Use cardinal multipliers even when the final word takes
                # the ordinal stem. The pinned CLDR rule recurses on both.
                head, stem = pattern.split("%%spellout-cardinal-stem:", 1)
                pattern = head + "%%spellout-cardinal-stem:" + stem.replace("<<", "<%spellout-cardinal<")
            return self.call(self.create, 9, pattern, -1, locale, None)
        return self.call(self.create, style, None, 0, locale, None)

    def values(self, tag, style, rule, numbers, *, builtin=False):
        if not builtin and tag.startswith("hi_Latn"):
            # Cross-check the compiled tokens by transforming complete native labels.
            yield from self.latin_hindi(self.values("hi", style, rule, numbers, builtin=True))
            return
        if builtin:
            handle = self.call(self.create, style, None, 0, tag.encode(), None)
        elif rule == "%spellout-ordinal" and tag.split("_")[0] in ordinal_rules.LANGUAGES:
            pattern = self.source(tag, style)[1]
            handle = self.call(self.create, 9, pattern, -1, tag.encode(), None)
        else:
            handle = self.open(tag, style)
        out = c.create_unicode_buffer(512)
        try:
            if builtin and self.call(self.actual, handle, 0).decode().split("_")[0] != tag.split("_")[0]:
                raise ValueError(f"ICU has no native formatter for {tag}")
            if rule:
                self.call(self.select, handle, 6, rule, -1)
            for n in numbers:
                self.call(self.render, handle, n, out, len(out), None)
                yield out.value
        finally:
            self.close(handle)

    @cache
    def source(self, tag, style):
        if tag.startswith("hi_Latn"):
            default, pattern = self.source("hi", style)
            # Translate literal text only. Keep the rule language unchanged.
            pieces = re.split(r"([\u0900-\u097f]+)", pattern)
            pieces[1::2] = list(self.latin_hindi(pieces[1::2]))
            return default, "".join(pieces)
        if tag == "root":
            return None
        lang = tag.split("_")[0]
        handle = self.open(tag, style)
        try:
            if lang not in CLDR and not self.local_rule(tag, style):
                actual = self.call(self.actual, handle, 0).decode()
                # ICU can silently select an unrelated system language.
                if actual.split("_")[0]!=tag.split("_")[0]:
                    return None
            self.call(self.get, handle, 6, self.out, len(self.out))
            default = self.out.value
            self.call(self.pattern, handle, 0, self.out, len(self.out))
            pattern = self.out.value
            if style == SPELL and lang in ordinal_rules.LANGUAGES:
                if "%spellout-ordinal" in pattern:
                    raise ValueError(f"Review local ordinal supplement for {tag}")
                pattern += ordinal_rules.supplement(lang, groups(pattern))
            return default, pattern
        finally:
            self.close(handle)

    def names(self, tag):
        source = self.source(tag, SPELL)
        if not source:
            raise ValueError(f"no local spellout data for {tag}")
        first, text = source
        if tag.split("_")[0]=="ko":
            first = "%spellout-cardinal-sinokorean"
        names = set(re.findall(r"^(%[^:]+):", text, re.M))
        ordinal = next((s for suffix in ("", "-masculine", "-common", "-reale", "-sinokorean", "-neuter")
                        if (s := "%spellout-ordinal"+suffix) in names), None)
        digits = self.source(tag, DIGITS)
        return first, ordinal, digits[0] if digits else None

    def labels(self, tag, numbers, indices):
        # The oracle invokes ICU directly. It never parses the compiled rules.
        names = self.names(tag)
        columns = [self.values(tag, DIGITS if i==2 else SPELL, names[i], numbers) for i in indices]
        for n, *words in zip(numbers,*columns,strict=True):
            for j,i in enumerate(indices):
                if i==2:
                    continue
                word = words[j]
                if tag.split("_")[0] in ("tr","az") and word.startswith("i"):
                    words[j] = "İ" + word[1:]
                else:
                    words[j] = word[:1].upper() + word[1:]
            yield ("\t".join([str(n),*words])+"\n").encode()


def sample(full):
    return range(1_000_000) if full else list(chain(
        range(2000), (k * 1000 + r for k in range(2, 1000) for r in (0, 1, 113, 999))))


def groups(source, limit=1_000_000):
    # ICU has already expanded optional clauses. Keep only the integer
    # branches up to six digits for words or the full u32 range for numeric ordinals.
    result = {}
    for line in source.split("\n"):
        if line.startswith("%"):
            rules = result[line[:-1]] = []
        elif match := re.fullmatch(r"(\d+)(?:/(\d+))?: (.*);",line):
            n, radix, text = match.groups()
            n, radix = int(n), int(radix or 10)
            if n>=limit:
                continue
            divisor = 1
            while divisor*radix<=n:
                divisor *= radix
            # toPattern escapes leading whitespace. A literal apostrophe
            # before a letter belongs to the literal text.
            rules.append((n,divisor,text[1:] if text.startswith("' ") else text))
    return result


def compile_rules(icu, tag):
    result = []
    ids = {}
    def add(name):
        if name is None:
            return -1
        if name not in ids:
            ids[name] = len(result)
            result.append(None)
            table = []
            for base, divisor, text in definitions[name]:
                def reference(m):
                    return m[1]+str(add(m[2]))+m[1]
                body = re.sub(r"([<>=])(%[^<>=]+)\1",reference,text.replace("=0=","=#="))
                stripped = re.sub(r"([<>=])(?:\d+|#|#,##0|#,##,##0)\1|\$\((?:cardinal|ordinal),[^)]+\)\$", "",body)
                if re.search(r"[<>=#$\[\]]",stripped):
                    raise ValueError((tag, name, text))
                table.append((base,divisor,body))
            if not table or table!=sorted(table):
                raise ValueError((tag,name,table))
            result[ids[name]] = tuple(table)
        return ids[name]

    first, ordinal, digits = icu.names(tag)
    definitions = groups(icu.source(tag,SPELL)[1])
    a,b = add(first),add(ordinal)
    if digits:
        definitions = groups(icu.source(tag,DIGITS)[1], 1 << 32)
    d = add(digits)
    # Recover the actual decimal symbols, including non-Latin digits.
    example, = icu.values(tag,DIGITS,None,[1234567890])
    run = re.search(r"(\d)([^\d]?)\d{3}$",re.sub(r"[^\d]*$","",example))
    if not run:
        raise ValueError((tag,example))
    zero = chr(ord(run[1])-7)
    return (a,b,d),tuple(result),zero,run[2]


def spellings(icu):
    languages = set()
    tags = set(icu.locales) | ordinal_rules.LOCAL_BOOKS.keys()
    for tag in sorted(tags):
        lang = tag.split("_")[0]
        if lang=="zh" or not icu.source(lang,SPELL):
            continue
        languages.add(lang)
        if icu.source(tag,SPELL):
            yield tag
    yield from sorted(languages - tags)


def literal(s):
    s = json.dumps(s,ensure_ascii=False)
    return "".join(c if c.isprintable() else "\\u{"+format(ord(c),"x")+"}" for c in s)


def likely_scripts(directory, languages):
    path = directory.parent / "supplemental" / "likelySubtags.xml"
    if not path.exists():
        path = directory / "likelySubtags.xml"
    raw = path.read_bytes()
    if sha256(raw).hexdigest() != "114019e183cffd98262c8c137d40d215124f80d9ba474a594d6ffa1b551b0a96":
        raise ValueError("expected unmodified CLDR 49 likelySubtags.xml")
    scripts = {}
    for entry in ElementTree.fromstring(raw).iter("likelySubtag"):
        lang, _, region = entry.attrib["from"].lower().partition("_")
        if lang in languages and len(region) < 4:
            scripts[lang, region] = entry.attrib["to"].lower().split("_")[1]
    return scripts


def script_function(scripts):
    lines = ["#[rustfmt::skip]",
             "pub(super) fn script(lang: &str, region: Option<&str>) -> Option<&'static str> {",
             "    Some(match (lang, region) {"]
    # Region exceptions precede language defaults.
    for (lang, region), script in sorted(scripts.items()):
        if region and script != scripts[lang, ""]:
            lines.append(f'        ("{lang}", Some("{region}")) => "{script}",')
    for (lang, region), script in sorted(scripts.items()):
        if not region:
            lines.append(f'        ("{lang}", _) => "{script}",')
    return "\n".join(lines + ["        _ => return None,", "    })", "}", "", ""])


def build(icu, dest):
    books, locales = {},{}
    tags = list(spellings(icu))
    scripts = likely_scripts(icu.directory, {tag.split("_")[0] for tag in tags} | {"zh"})
    for tag in tags:
        roots, book, zero, gap = compile_rules(icu,tag)
        index = books.setdefault(book,len(books))
        lang, *parts = tag.lower().split("_")
        region = next((p for p in parts if len(p) in (2, 3)), "")
        script = next((p for p in parts if len(p) == 4),
                      scripts.get((lang, region), scripts[lang, ""]))
        key = "-".join(filter(None, (lang, script, region)))
        spec = (index, roots, zero, gap)
        if locales.setdefault(key, spec) != spec:
            raise ValueError(f"conflicting spellings for {tag} and {key}")
    tables = []
    for book in books:
        tables.append("    &[\n")
        for group in book:
            tables.append("        &[\n")
            for n,d,body in group:
                tables.append(f"            ({n},{d},{literal(body)}),\n")
            tables.append("        ],\n")
        tables.append("    ],\n")
    rows = []
    for key, spec in sorted(locales.items()):
        parent = key.rpartition("-")[0]
        if locales.get(parent)==spec:
            continue
        index,roots,zero,gap = spec
        rows.append(f'    ("{key}", {index}, {list(roots)}, {literal(zero+gap)}),\n')
    source = ("// Generated by tests/office/number_spelling.py from ICU 78, CLDR 49 and local number rules.\n"
              "// Unicode data notices in LICENSE-UNICODE. Do not edit by hand.\n"
              "use super::{Book, Locale};\n\n"+script_function(scripts)+"#[rustfmt::skip]\n"
              "pub(super) static LOCALES: &[Locale] = &[\n"+"".join(rows)+"];\n\n"
              "#[rustfmt::skip]\npub(super) static BOOKS: &[Book] = &[\n"+"".join(tables)+"];\n")
    dest.write_text(source,encoding="utf8",newline="\n")
    print(len(tags),"locales",len(rows),"keys",len(books),"rule tables")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("program",type=Path)
    p.add_argument("locale",help="locale tag or all")
    p.add_argument("--rules",type=Path,help="CLDR release-49 common/rbnf directory")
    p.add_argument("--rows",type=Path)
    p.add_argument("--matrix",type=Path,help="group matching independent label digests by locale")
    p.add_argument("--full",action="store_true")
    p.add_argument("--generate",type=Path,help="write production tables for all locales")
    args = p.parse_args()
    icu = ICU(args.program,args.rules)
    if args.generate:
        if args.locale!="all" or not args.rules:
            p.error("generation requires all and --rules")
        build(icu,args.generate)
        return
    if args.locale=="all" and (args.rows or not args.rules):
        p.error("all requires --rules and cannot be used with --rows")
    if args.matrix and (args.locale!="all" or args.full):
        p.error("--matrix requires all without --full")
    matrix = {}
    numbers = sample(args.full)
    if args.locale == "all":
        tags = list(spellings(icu))
        available = set(tags)
        scripts = likely_scripts(args.rules, {tag.split("_")[0] for tag in tags})
        for (lang, region), script in sorted(scripts.items()):
            if region and script != scripts[lang, ""]:
                alias = f"{lang}_{region.upper()}"
                if alias not in available and icu.regional_rule(alias, available):
                    tags.append(alias)
    else:
        lang, *parts = args.locale.replace("-", "_").split("_")
        fields = [lang.lower()]
        for part in parts:
            if len(part) <= 1:
                break
            if len(part) in (2, 3, 4):
                fields.append(part.title() if len(part) == 4 else part.upper())
        tags = ["_".join(fields)]
        available = set(icu.locales) | ordinal_rules.LOCAL_BOOKS.keys()
    for requested in tags:
        tag = icu.regional_rule(requested, available)
        if not tag or not icu.source(tag, SPELL):
            p.error(f"no local script for {requested}")
        names = icu.names(tag)
        indices = [i for i,name in enumerate(names) if name]
        digest = sha256()
        stream = args.rows.open("wb") if args.rows else None
        try:
            for row in icu.labels(tag,numbers,indices):
                digest.update(row)
                if stream:
                    stream.write(row)
        finally:
            if stream:
                stream.close()
        locale = requested.replace("_","-")
        mask = "".join(map(str,indices))
        if args.matrix:
            matrix.setdefault((mask,digest.hexdigest()),[]).append(locale)
        else:
            print(locale,len(numbers),digest.hexdigest(),mask,flush=True)
    if args.matrix:
        rows = [f"{mask}\t{digest}\t{' '.join(tags)}\n" for (mask,digest),tags in matrix.items()]
        args.matrix.write_text("".join(rows),encoding="utf8",newline="\n")


if __name__ == "__main__":
    main()
