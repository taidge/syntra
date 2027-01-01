"""Independent full-range Writer number spelling digests. No generated RBNF or Rust input."""
import argparse
from functools import cache
from hashlib import sha256
from pathlib import Path

from number_spelling import DIGITS, ICU, SPELL


@cache
def estonian_part(n, last):
    # Fixed-width groups of three. All non-final components take genitive.
    gen = "nulli ühe kahe kolme nelja viie kuue seitsme kaheksa üheksa".split()
    ordinal = "nullis esimene teine kolmas neljas viies kuues seitsmes kaheksas üheksas".split()
    h, rem = divmod(n, 100)
    t, u = divmod(rem, 10)
    words = []
    if h:
        words.append(("" if h == 1 else gen[h]) + ("sajas" if last and not rem else "saja"))
    if t:
        prefix = gen[u] + "teist" if t == 1 and u else "" if t == 1 else gen[t]
        words.append(prefix + ("kümnes" if last and (t == 1 or not u) else "kümne"))
    if n == 0 or (u and t != 1):
        words.append((ordinal if last else gen)[u])
    return " ".join(words)


def estonian(n):
    thousands, rest = divmod(n, 1000)
    parts = []
    if thousands:
        if thousands > 1:
            parts.append(estonian_part(thousands, False))
        parts.append("tuhande" if rest else "tuhandes")
    if rest or n == 0:
        parts.append(estonian_part(rest, True))
    return " ".join(parts)


LATVIAN_ENDINGS = dict(zip(
    "nulle viens divi trīs četri pieci seši septiņi astoņi deviņi".split(),
    "nulles pirmais otrais trešais ceturtais piektais sestais septītais astotais devītais".split(),
    strict=True,
))


def latvian(cardinal):
    left, space, last = cardinal.replace("tūkstoši", "tūkstoš").rpartition(" ")
    return left + space + LATVIAN_ENDINGS.get(last, last+"ais")


@cache
def georgian_group(n, ordinal):
    # A group consists of hundreds, scores and units below twenty.
    units = ("ნული ერთი ორი სამი ოთხი ხუთი ექვსი შვიდი რვა ცხრა ათი თერთმეტი "
             "თორმეტი ცამეტი თოთხმეტი თხუთმეტი თექვსმეტი ჩვიდმეტი თვრამეტი ცხრამეტი").split()
    endings = ("ნულოვანი მეერთე მეორე მესამე მეოთხე მეხუთე მეექვსე მეშვიდე მერვე მეცხრე მეათე "
               "მეთერთმეტე მეთორმეტე მეცამეტე მეთოთხმეტე მეთხუთმეტე მეთექვსმეტე "
               "მეჩვიდმეტე მეთვრამეტე მეცხრამეტე").split()
    h, rest = divmod(n, 100)
    twenties,u = divmod(rest, 20)
    parts = []
    if h:
        stem = "– ას ორას სამას ოთხას ხუთას ექვსას შვიდას რვაას ცხრაას".split()[h]
        if not rest:
            return "მე"+stem+"ე" if ordinal else stem+"ი"
        parts.append(stem)
    if twenties:
        stem = "– ოც ორმოც სამოც ოთხმოც".split()[twenties]
        if u:
            parts.append(stem+"და")
        else:
            parts.append("მე"+stem+"ე" if ordinal else stem+"ი")
    if u or not n:
        parts.append((endings if ordinal else units)[u])
    return "\u00ad".join(parts)


def georgian(n):
    if n == 1:
        return "პირველი"
    thousands, rest = divmod(n, 1000)
    if not thousands:
        return georgian_group(rest, True)
    factor = georgian_group(thousands, False) if thousands > 1 else ""
    if not rest:
        return "მე"+factor+"ათასე"
    return (factor+" " if factor else "")+"ათას "+georgian_group(rest, True)


@cache
def nynorsk_group(n):
    small = ("nullte første andre tredje fjerde femte sjette sjuande åttande niande "
             "tiande ellevte tolvte trettande fjortande femtande sekstande syttande "
             "attande nittande").split()
    h, rest = divmod(n, 100)
    t, u = divmod(rest, 10)
    prefix = ""
    if h:
        count = ["","","to ","tre ","fire ","fem ","seks ","sju ","åtte ","ni "][h]
        if not rest:
            return count+"hundrede"
        prefix = count+"hundre og "
    if t < 2:
        return prefix+small[rest]
    if not u:
        return prefix+"tjuande trettiande førtiande femtiande sekstiande syttiande åttiande nittiande".split()[t-2]
    tens = "tjue tretti førti femti seksti sytti åtti nitti".split()
    return prefix+tens[t-2]+"\u00ad"+small[u]


def nynorsk(n, factors):
    thousands, rest = divmod(n, 1000)
    if not thousands:
        return nynorsk_group(rest)
    leading = factors[thousands]+" " if thousands > 1 else ""
    if not rest:
        return leading+"tusende"
    return leading + ("tusen og " if rest<100 else "tusen ") + nynorsk_group(rest)


@cache
def macedonian_group(n, ordinal):
    # Decompose one three-digit group into words, then inflect only its
    # last word. Return the pieces separately for the conjunction.
    units = ("нула една две три четири пет шест седум осум девет десет единаесет "
             "дванаесет тринаесет четиринаесет петнаесет шеснаесет седумнаесет "
             "осумнаесет деветнаесет").split()
    tens = "дваесет триесет четириесет педесет шеесет седумдесет осумдесет деведесет".split()
    hundreds = "сто двесте триста четиристотини петстотини шестотини седумстотини осумстотини деветстотини".split()
    h, rest = divmod(n, 100)
    words = [hundreds[h-1]] if h else []
    if rest >= 20:
        t, rest = divmod(rest, 10)
        words.append(tens[t-2])
    if rest or not words:
        words.append(units[rest])
    if ordinal:
        if h and n % 100 == 0:
            words[-1] = {1:"стоти", 6:"шестотен"}.get(h, units[h] + "стотен")
        elif rest < 9 and (rest or not n):
            words[-1] = "нулти прв втор трет четврт петти шести седми осми".split()[rest]
        else:
            words[-1] += "ти"
    return " ".join(words[:-1]), words[-1]


def macedonian(n):
    k, rest = divmod(n, 1000)
    prefix = ""
    if k:
        if k != 1:
            head, last = macedonian_group(k, False)
            prefix = (head + " и " if head else "") + last + " "
        if not rest:
            return prefix + "илјаден"
        prefix += "илјада" if prefix.endswith("една ") or k == 1 else "илјади"
    head, last = macedonian_group(rest, True)
    leading = (prefix + " " + head).strip()
    return (leading + " и " if leading else "") + last


@cache
def bosnian_group(n, feminine):
    # Decompose a three-digit group by position. Keep both the cardinal
    # and the ordinal so they can be checked against each other at carries.
    small = ("nula jedan dva tri četiri pet šest sedam osam devet deset jedanaest dvanaest "
             "trinaest četrnaest petnaest šesnaest sedamnaest osamnaest devetnaest").split()
    if feminine:
        small[1:3] = ["jedna", "dvije"]
    h, rest = divmod(n, 100)
    parts = []
    if h:
        parts.append("sto dvjesto tristo četiristo petsto šeststo sedamsto osamsto devetsto".split()[h-1])
    if rest >= 20:
        t, rest = divmod(rest, 10)
        parts.append("dvadeset trideset četrdeset pedeset šezdeset sedamdeset osamdeset devedeset".split()[t-2])
    if rest or not n:
        parts.append(small[rest])
    cardinal = " ".join(parts)
    if not n or 0 < rest < 9:
        parts[-1] = "nulti prvi drugi treći četvrti peti šesti sedmi osmi".split()[rest]
    else:
        parts[-1] += "ti" if n % 100 == 0 else "i"
    return cardinal, " ".join(parts)


def bosnian_reference():
    # Convert the complete Latin labels with an independent alphabet table.
    letters = str.maketrans("abvgdđežzijklmnoprstćufhcčš", "абвгдђежзијклмнопрстћуфхцчш")
    digests = [sha256(), sha256()]
    for n in range(1_000_000):
        k, r = divmod(n, 1000)
        cardinal, ordinal = bosnian_group(r, False)
        if k:
            factor = bosnian_group(k, True)[0] if k > 1 else ""
            few = k % 10 in (2, 3, 4) and k % 100 not in (12, 13, 14)
            prefix = (factor + " " if factor else "") + ("hiljade" if few else "hiljada")
            if r:
                prefix = "hiljadu" if k == 1 else prefix
                cardinal, ordinal = prefix + " " + cardinal, prefix + " " + ordinal
            else:
                cardinal, ordinal = prefix, factor + "hiljaditi"
        text = f"{cardinal}\t{ordinal}"
        for digest, row in zip(digests, (text, text.translate(letters).replace("лј", "љ")), strict=True):
            a, b = row.split("\t")
            digest.update(f"{n}\t{a.capitalize()}\t{b.capitalize()}\n".encode())
    for tag, digest in zip(("bs-Latn", "bs-Cyrl"), digests, strict=True):
        print(tag, digest.hexdigest(), flush=True)


def albanian(cardinal):
    if cardinal == "zero":
        return cardinal
    if cardinal == "një":
        return "i parë"
    words = cardinal.split(" e ")
    last = words.pop()
    if last.endswith(" mijë"):
        last = last.removesuffix(" mijë") + "mijtë"
    elif last.endswith("qind"):
        last += "të"
    elif last.endswith("zet"):
        last += "ë"
    else:
        last = {"një":"njëtë", "dy":"dytë", "tre":"tretë", "katër":"katërt", "pesë":"pestë"}.get(last, last)
    prefix = "".join(w.removesuffix("ë") + "e" for w in words)
    return "i " + (prefix + last).replace(" ", "")


@cache
def icelandic_group(n, ordinal, factor=False):
    # Build a sequence of components, then join the last two with og.
    units = "núll eitt tvö þrjú fjögur fimm sex sjö átta níu tíu ellefu tólf þrettán fjórtán fimmtán sextán sautján átján nítján".split()
    small = "núllti fyrsti annar þriðji fjórði fimmti sjötti sjöundi áttundi níundi tíundi ellefti tólfti þrettándi fjórtándi fimmtándi sextándi sautjándi átjándi nítjándi".split()
    tens = ("tuttugasti þrítugasti fertugasti fimmtugasti sextugasti sjötugasti áttugasti nítugasti"
            if ordinal else "tuttugu þrjátíu fjörutíu fimmtíu sextíu sjötíu áttatíu níutíu").split()
    h, r = divmod(n, 100)
    words = []
    if h:
        word = "hundrað" if h == 1 else units[h] + " hundruð"
        words.append(word + ("asti" if ordinal and r < 20 else ""))
    if r >= 20:
        words.append(tens[r//10 - 2])
        r %= 10
    if r or not n:
        if not factor:
            units[1:5] = ["einn", "tveir", "þrír", "fjórir"]
        words.append((small if ordinal else units)[r])
    return " ".join(words[:-1]) + " og " + words[-1] if len(words) > 1 else words[0]


def icelandic(n, ordinal):
    k, r = divmod(n, 1000)
    if not k:
        return icelandic_group(n, ordinal)
    bare = k == 1 and (not r or (ordinal and r < 20))
    factor = "" if bare else icelandic_group(k, False, True) + " "
    prefix = factor + ("þúsundasti" if ordinal and r < 20 else "þúsund")
    if not r:
        return prefix
    tail = icelandic_group(r, ordinal)
    return prefix + (" " if " og " in tail else " og ") + tail


@cache
def sami_group(n, ordinal):
    units = "nolla okta guokte golbma njeallje vihtta guhtta čieža gávcci ovcci".split()
    last = "nolla vuosttaš nubbi goalmmát njealját viđát guđát čihččet gávccát ovccát".split()
    h, r = divmod(n, 100)
    t, u = divmod(r, 10)
    parts = []
    if h:
        if h > 1:
            parts.append(units[h])
        parts.append("čuođát" if ordinal and not r else "čuođi")
    if t == 1 and u:
        parts.extend([units[u], "nuppe", "logát" if ordinal else "lohkái"])
    else:
        if t > 1:
            parts.append(units[t])
        if t:
            parts.append("logát" if ordinal and not u else "logi")
        if u or not n:
            parts.append((last if ordinal else units)[u])
    return "\u00ad".join(parts)


def northern_sami(n, ordinal):
    k, r = divmod(n, 1000)
    if not k:
        return sami_group(r, ordinal)
    prefix = sami_group(k, False) + "\u00ad" if k > 1 else ""
    if not r:
        return prefix + ("duháhat" if ordinal else "duhát")
    return prefix + "duhát " + sami_group(r, ordinal)


@cache
def welsh_group(n, style):
    # Split complete three-digit groups. The scale multiplier has its
    # own gender, and loses the last t of cant before mil.
    h, tail = divmod(n, 100)
    t, u = divmod(tail, 10)
    hundred = ("", "cant", "dau gant", "tri chant", "pedwar cant", "pum cant",
               "chwe chant", "saith cant", "wyth cant", "naw cant")[h]
    if not tail:
        return hundred[:-1] + {"scale":" mil", "ordinal":"fed", "number":"t"}[style]
    if t and not u and style == "ordinal":
        part = ("", "degfed", "dau ddegfed", "tri degfed", "pedwar degfed",
                "pum degfed", "chwe degfed", "saith degfed", "wyth degfed", "naw degfed")[t]
    else:
        part = ""
        if t:
            part = ("", "un deg" if u else "deg", "dau ddeg", "tri deg", "pedwar deg",
                    "pum deg", "chwe deg", "saith deg", "wyth deg", "naw deg")[t]
        if u:
            unit = {"number": ("", "un", "dau", "tri", "pedwar", "pump", "chwech", "saith", "wyth", "naw"),
                    "ordinal": ("", "unfed", "eilfed", "trydydd", "pedwerydd", "pumed", "chweched", "seithfed", "wythfed", "nawfed"),
                    "scale": ("", "un", "dwy", "tair", "pedair", "pum", "chwe", "saith", "wyth", "naw")}[style][u]
            part = (part + " " + unit).strip()
        if style == "scale":
            part += " fil" if u in (1, 2) else " mil"
    return hundred + welsh_join(tail, part) if h else part


def welsh_join(remainder, text):
    if remainder > 10:
        return " " + text
    if text.startswith(("u", "ei", "w")):
        return " ac " + text
    if remainder == 3:
        return " a th" + text[1:]
    if remainder in (4, 5):
        return " a ph" + text[1:]
    return " a " + text


def welsh(n):
    if n < 3:
        return (("dim", "dim", "0"), ("un", "cyntaf", "1af"), ("dau", "ail", "2il"))[n]
    thousands, rest = divmod(n, 1000)
    prefix = "" if not thousands else "mil" if thousands == 1 else welsh_group(thousands, "scale")
    def text(style):
        if not rest:
            return prefix + ("fed" if style == "ordinal" else "")
        tail = welsh_group(rest, style)
        return prefix + welsh_join(rest, tail) if prefix else tail
    suffix = {3:"ydd", 4:"ydd", 5:"ed", 6:"ed"}.get(n % 10, "fed")
    return text("number"), text("ordinal"), f"{n:,}{suffix}"


def adlam_reference():
    # Independent whole-word forms, indexed by decimal components. Neither
    # the generated transliteration nor ICU's Fula rule engine is used.
    units = [
        "𞤩𞤮𞤤𞤵𞤥 𞤺𞤮𞤮 𞤯𞤭𞤯𞤭 𞤼𞤢𞤼𞤭 𞤲𞤢𞤱𞤭 𞤶𞤮𞤱𞤭 𞤶𞤫𞥅𞤺𞤮𞤮 𞤶𞤫𞥅𞤯𞤭𞤯𞤭 𞤶𞤫𞥅𞤼𞤢𞤼𞤭 𞤶𞤫𞥅𞤲𞤢𞤱𞤭".split(),
        "𞤩𞤮𞤤𞤵𞤥 𞤢𞤪𞤢𞤲𞤣𞤫 𞤯𞤭𞤯𞤢𞤩𞤮 𞤼𞤢𞤼𞤭𞤢𞤩𞤮 𞤲𞤢𞤱𞤢𞤩𞤮 𞤶𞤮𞤱𞤢𞤩𞤮 𞤶𞤫𞥅𞤢𞤪𞤢𞤲𞤣𞤫 𞤶𞤫𞥅𞤯𞤭𞤯𞤢𞤩𞤮 𞤶𞤫𞥅𞤼𞤢𞤼𞤢𞤩𞤮 𞤶𞤫𞥅𞤲𞤢𞤱𞤢𞤩𞤮".split(),
    ]

    def group(n, forms):
        hundred, rest = divmod(n, 100)
        ten, one = divmod(rest, 10)
        parts = []
        if hundred:
            parts.append("𞤼𞤫𞤥𞤫𞤣𞤫𞤪𞤫 " + forms[hundred])
        if ten:
            parts.append({1:"𞤧𞤢𞤨𞥆𞤮", 2:"𞤲𞤮𞥅𞤺𞤢𞤧"}.get(ten, "𞤷𞤫𞤨𞤢𞤲𞥁𞤫 " + forms[ten]))
        if one or not n:
            parts.append(forms[one])
        return " 𞤫 ".join(parts)

    tables = [[group(n, forms) for n in range(1000)] for forms in units]
    symbols = str.maketrans("0123456789,", "𞥐𞥑𞥒𞥓𞥔𞥕𞥖𞥗𞥘𞥙⹁")
    digest = sha256()
    for n in range(1_000_000):
        k, r = divmod(n, 1000)
        digest.update(str(n).encode())
        for table in tables:
            text = table[r]
            if k:
                text = "𞤵𞤶𞤵𞤲𞤫𞤪𞤫 " + table[k] + (" 𞤫 " + text if r else "")
            digest.update(("\t" + text.capitalize()).encode())
        digest.update(("\t" + f"{n:,}".translate(symbols) + ".\n").encode())
    print("ff-Adlm", digest.hexdigest(), flush=True)


def hindi_latin_reference():
    # Independent Roman word list and lakh decomposition. No ICU rule parser
    # or transliterator participates in this exhaustive check.
    words = """
        śūn'ya ēka dō tīna cāra pām̐ca chaha sāta āṭha nau
        dasa gyāraha bāraha tēraha caudaha pandraha sōlaha satraha aṭhāraha unnīsa
        bīsa ikkīsa bā'īsa tē'īsa caubīsa paccīsa chabbīsa sattā'īsa aṭṭhā'īsa unatīsa
        tīsa ikatīsa battīsa taintīsa cauntīsa paintīsa chattīsa saintīsa aṛatīsa unatālīsa
        cālīsa ikatālīsa bayālīsa taintālīsa cauvālīsa paintālīsa chiyālīsa saintālīsa aṛatālīsa unacāsa
        pacāsa ikyāvana bāvana tirēpana cauvana pacapana chappana sattāvana aṭṭhāvana unasaṭha
        sāṭha ikasaṭha bāsaṭha tirēsaṭha caunsaṭha painsaṭha chiyāsaṭha saṛasaṭha aṛasaṭha unahattara
        sattara ikahattara bahattara tihattara cauhattara pacahattara chihattara satahattara aṭhahattara unāsī
        as'sī ikyāsī bayāsī tirāsī caurāsī pacāsī chiyāsī sattāsī aṭṭhāsī navāsī
        nabbē ikyānabē bānabē tirānabē caurānabē pan̄cānabē chiyānabē sattānabē aṭṭhānabē nin'yānabē
    """.split()
    assert len(words) == 100
    special = {1:"pahalā", 2:"dūsarā", 3:"tīsarā", 4:"cauthā", 6:"chaṭhā"}
    endings = {1:"lā", 2:"rā", 3:"rā", 4:"thā", 6:"ṭhā"}
    digest = sha256()
    for n in range(1_000_000):
        lakh, rest = divmod(n, 100_000)
        thousand, rest = divmod(rest, 1000)
        hundred, last = divmod(rest, 100)
        parts = [words[i] + suffix for i, suffix in
                 [(lakh, " lākha"), (thousand, " hazāra"), (hundred, " sau"), (last, "")] if i]
        card = " ".join(parts) or words[0]
        ordinal = special.get(n, card + "vām̐")
        digits = f"{n:,}" if not lakh else f"{lakh},{thousand:02},{rest:03}"
        digest.update(f"{n}\t{card.capitalize()}\t{ordinal.capitalize()}\t{digits}{endings.get(n, 'vām̐')}\n".encode())
    print("hi-Latn", digest.hexdigest(), flush=True)


def punjabi_reference(icu):
    # Read lexical entries only. Neither CLDR recursion nor ICU formatting
    # participates in grouping, selecting the final stem or rendering digits.
    from ordinal_rules import SHAHMUKHI

    raw = icu.xml("pa").findtext('.//rulesetGrouping[@type="SpelloutRules"]/rbnfRules')

    def words(group, count):
        lines = raw.split("\n" + group + ":")[1].split("\n%")[0].splitlines()
        data = dict(line[:-1].split(": ", 1) for line in lines if line[:1].isdigit())
        return [data[str(i)] for i in range(count)]

    guru = words("%spellout-cardinal", 100)
    stems = words("%%spellout-cardinal-stem", 100)
    first = words("%spellout-ordinal-masculine", 5)
    shah = SHAHMUKHI.copy()
    shah[11:19] = "گیارھ بارھ تیرھ چود پندر سولھ ستارھ اٹھارھ".split()
    shah[49] = "اننج"
    shah[51:59] = "اکونج بونج ترونج چرنج پچونج چھپنج ستونج اٹھونج".split()
    shah[89] = "انان"
    shah[91:] = "اکان بان تران چران پچان چھیان ستان اٹھان نڑنان".split()
    for tag, lexicon, roots, special, scales, suffix, symbols in [
        ("pa-Guru", guru, stems, first, "ਲੱਖ ਹਜ਼ਾਰ ਸੌ", "ਵਾਂ", "0123456789,"),
        ("pa-Arab", SHAHMUKHI, shah, "صفرواں پہلا دوجا تیجا چوتھا".split(),
         "لکھ ہزار سو", "واں", "۰۱۲۳۴۵۶۷۸۹٬"),
    ]:
        units = list(zip((100000, 1000, 100), scales.split(), strict=True))
        trans = str.maketrans("0123456789,", symbols)
        digest = sha256()
        for n in range(1_000_000):
            rest, parts = n, []
            for scale, name in units:
                count, rest = divmod(rest, scale)
                if count:
                    parts.extend((lexicon[count], name))
            if rest or not n:
                parts.append(lexicon[rest])
            card = " ".join(parts)
            if rest:
                parts[-1] = roots[rest]
            ordinal = special[n] if n < 5 else " ".join(parts) + suffix
            digits = f"{n:,}" if n < 100000 else f"{n // 100000},{n // 1000 % 100:02},{n % 1000:03}"
            digest.update(f"{n}\t{card}\t{ordinal}\t{digits.translate(trans)}{suffix}\n".encode())
        print(tag, digest.hexdigest(), flush=True)


def kazakh_reference(icu):
    # Keep all three native ICU formatters independent of the local rules.
    # Transliterate the final phrases, including suffixes, word by word.
    alphabet = str.maketrans("абгеғжзиікқлмнңоөпрстуүшы", "ابگەعجزيىكقلمنڭووپرستۋۇشى")

    @cache
    def arabic(word):
        front = any(c in word for c in "іөү") and not any(c in word for c in "екг")
        return ("ء" if front else "") + word.translate(alphabet)

    native, converted = sha256(), sha256()
    numbers = range(1_000_000)
    cards = icu.values("kk", SPELL, None, numbers, builtin=True)
    ords = icu.values("kk", SPELL, "%spellout-ordinal", numbers, builtin=True)
    labels = icu.values("kk", DIGITS, None, numbers, builtin=True)
    for n, card, ordinal, label in zip(numbers, cards, ords, labels, strict=True):
        ordinal = ordinal.replace("қырықыншы", "қырқыншы")
        native.update(f"{n}\t{card.capitalize()}\t{ordinal.capitalize()}\t{label}\n".encode())
        a = " ".join(map(arabic, card.split()))
        b = " ".join(map(arabic, ordinal.split()))
        c = label.replace("\u00a0", ",").replace("ші", "ءشى").replace("шы", "شى")
        converted.update(f"{n}\t{a}\t{b}\t{c}\n".encode())
    print("kk", native.hexdigest(), flush=True)
    print("kk-Arab", converted.hexdigest(), flush=True)


def kyrgyz_reference(icu):
    # Read the original Cyrillic cardinal phrase directly from ICU. Apply
    # whole-word substitutions, independently of the generated grammar.
    native = "нөл бир эки үч төрт беш алты жети сегиз тогуз он жыйырма отуз кырк элүү алтымыш жетимиш сексен токсон жүз миң".split()
    latin = "nöl bir eki üch tört besh altï jeti segiz toguz on jïyïrma otuz kïrk elüü altïmïsh jetimish seksen tokson jüz ming".split()
    ordinals = [
        "нөлүнчү биринчи экинчи үчүнчү төртүнчү бешинчи алтынчы жетинчи сегизинчи тогузунчу онунчу жыйырманчы отузунчу кыркынчы элүүнчү алтымышынчы жетимишинчи сексенинчи токсонунчу жүзүнчү миңинчи",
        "nölünchü birinchi ekinchi üchünchü törtünchü beshinchi altïnchï jetinchi segizinchi toguzunchu onunchu jïyïrmanchï otuzunchu kïrkïnchï elüünchü altïmïshïnchï jetimishinchi sekseninchi toksonunchu jüzünchü minginchi",
    ]
    arabic = "نۅل بئر ەكى ۉچ تۅرت بەش التى جەتى سەگىز توعۇز ون جىيىرما وتۇز قىرق ەلۉۉ التىمىش جەتىمىش سەكسەن توقسون جۉز مئڭ".split()
    endings = "ۉنچۉ ىنچى نچى ۉنچۉ ۉنچۉ ىنچى نچى نچى ىنچى ۇنچۇ ۇنچۇ نچى ۇنچۇ ىنچى نچۉ ىنچى ىنچى ىنچى ۇنچۇ ۉنچۉ ىنچى".split()
    tables = [
        ("ky", native, ordinals[0].split()),
        ("ky-Latn", latin, ordinals[1].split()),
        ("ky-Arab", arabic, [w + e for w, e in zip(arabic, endings, strict=True)]),
    ]
    scripts = [(tag, dict(zip(native, words, strict=True)), dict(zip(native, forms, strict=True)), sha256())
               for tag, words, forms in tables]
    for n, phrase in enumerate(icu.values("ky", SPELL, None, range(1_000_000), builtin=True)):
        digits = f"{n:,}-".replace(",", "\u00a0")
        *prefix, last = phrase.split()
        for _, words, forms, digest in scripts:
            head = "".join(words[w] + " " for w in prefix)
            word = head + words[last]
            ordinal = head + forms[last]
            digest.update(f"{n}\t{word.capitalize()}\t{ordinal.capitalize()}\t{digits}\n".encode())
    for tag, _, _, digest in scripts:
        print(tag, digest.hexdigest(), flush=True)


def jawi_reference(icu):
    # The installed Malay cardinal formatter supplies word boundaries.
    # No local RBNF, scale rules or ordinal formatter participate here.
    roman = "kosong satu dua tiga empat lima enam tujuh lapan sembilan sepuluh sebelas belas puluh seratus ratus seribu ribu"
    jawi = "صفر ساتو دوا تيݢ امڤت ليم انم توجوه لاڤن سمبيلن سڤولوه سبلس بلس ڤولوه سراتوس راتوس سريبو ريبو"
    words = dict(zip(roman.split(), jawi.split(), strict=True))
    irregular = {"satu": "ڤرتام", "empat": "کأمڤت", "lima": "کليما", "enam": "کأنم"}
    digest = sha256()
    for n, phrase in enumerate(icu.values("ms", SPELL, None, range(1_000_000), builtin=True)):
        tokens = phrase.split()
        card = " ".join(map(words.__getitem__, tokens))
        first = tokens[0]
        ordinal = irregular.get(first, "ک" + words[first]) + card[len(words[first]):]
        digest.update(f"{n}\t{card}\t{ordinal}\tک-{n:,}\n".encode())
    print("ms-Arab", digest.hexdigest(), flush=True)


def azerbaijani_reference(script):
    # Independent vocabulary and decimal decomposition. The last component
    # supplies both the spelled ordinal and its two-letter abbreviation.
    digits_table = str.maketrans(",", ".")
    if script == "Arab":
        digits_table = str.maketrans("0123456789,", "۰۱۲۳۴۵۶۷۸۹٬")
        card = "صیفیر بیر ایکی اوچ دؤرد بئش آلتی یئددی سککیز دوققوز اون ایییرمی اوتوز قیرخ اللی آلتمیش یئتمیش سکسن دوخسان یوز مین"
        order = "صیفیرینجی بیرینجی ایکینجی اوچونجو دؤردونجو بئشینجی آلتینجی یئددینجی سککیزینجی دوققوزونجو اونونجو ایییرمینجی اوتوزونجو قیرخینجی اللینجی آلتمیشینجی یئتمیشینجی سکسنینجی دوخسانینجی یوزونجو مینینجی"
    elif script == "Cyrl":
        card = "сыфыр бир ики үч дөрд беш алты једди сәккиз доггуз он ијирми отуз гырх әлли алтмыш јетмиш сәксән дохсан јүз мин"
        order = "сыфырынҹы биринҹи икинҹи үчүнҹү дөрдүнҹү бешинҹи алтынҹы једдинҹи сәккизинҹи доггузунҹу онунҹу ијирминҹи отузунҹу гырхынҹы әллинҹи алтмышынҹы јетмишинҹи сәксәнинҹи дохсанынҹы јүзүнҹү мининҹи"
    else:
        card = "sıfır bir iki üç dörd beş altı yeddi səkkiz doqquz on iyirmi otuz qırx əlli altmış yetmiş səksən doxsan yüz min"
        order = "sıfırıncı birinci ikinci üçüncü dördüncü beşinci altıncı yeddinci səkkizinci doqquzuncu onuncu iyirminci otuzuncu qırxıncı əllinci altmışıncı yetmişinci səksəninci doxsanıncı yüzüncü mininci"
    card, order = card.split(), order.split()

    def group(n):
        h, rest = divmod(n, 100)
        t, u = divmod(rest, 10)
        return ([h] if h > 1 else []) + ([19] if h else []) + ([9+t] if t else []) + ([u] if u else [])

    def title(word):
        return "İ" + word[1:] if word.startswith("i") else word.capitalize()

    groups = [group(i) for i in range(1000)]
    digest = sha256()
    for n in range(1_000_000):
        k, r = divmod(n, 1000)
        parts = ((groups[k] if k > 1 else []) + [20] if k else []) + groups[r] or [0]
        prefix = "".join(card[i] + " " for i in parts[:-1])
        a, b = card[parts[-1]], order[parts[-1]]
        digits = f"{n:,}".translate(digits_table) + "-" + b[-2:]
        digest.update(f"{n}\t{title(prefix+a)}\t{title(prefix+b)}\t{digits}\n".encode())
    print("az-" + script, digest.hexdigest(), flush=True)


def welsh_reference():
    digest = sha256()
    for n in range(1_000_000):
        a, b, c = welsh(n)
        digest.update(f"{n}\t{a.capitalize()}\t{b.capitalize()}\t{c}\n".encode())
    print("cy", digest.hexdigest(), flush=True)


@cache
def faroese_group(n, ordinal, multiplier=False):
    card = "null ein tveir tríggir fýra fimm seks sjey átta níggju tíggju ellivu tólv trettan fjúrtan fimtan sekstan seytjan átjan nítjan".split()
    order = "null fyrsti annar triði fjórði fimti sætti sjeyndi áttandi níggjundi tíggjundi ellivti tólvti trettandi fjúrtandi fimtandi sekstandi seytjandi átjandi nítjandi".split()
    neuter = ["null", "eitt", "tvey", "trý", *card[4:]]
    h, r = divmod(n, 100)
    words = []
    if h:
        if h > 1:
            words.append(neuter[h])
        words.append("hundrandi" if ordinal and r < 20 else "hundrað")
        if not r:
            return " ".join(words)
        if not ordinal or r < 20:
            words.append("og")
    if r < 20:
        words.append((order if ordinal else neuter if multiplier else card)[r])
    else:
        tens = ("tjúgundi tretivundi fjørutindi hálvtrýssinstjúgundi trýssinstjúgundi hálvfjerðsinstjúgundi fýrsinstjúgundi hálvfemsinstjúgundi"
                if ordinal else "tjúgu tretivu fjøruti hálvtrýss trýss hálvfjerðs fýrs hálvfems").split()
        t, u = divmod(r, 10)
        prefix = "" if not u else "einog" if u == 1 else neuter[u] + "og"
        words.append(prefix + tens[t-2])
    return " ".join(words)


def faroese(n, ordinal):
    k, r = divmod(n, 1000)
    if not k:
        return faroese_group(n, ordinal)
    head = faroese_group(k, False, True) + " " if k > 1 else ""
    head += "túsundi" if ordinal and r < 20 else "túsund"
    if not r:
        return head
    join = " og " if r < (20 if ordinal else 100) else " "
    return head + join + faroese_group(r, ordinal)


def paired_reference(tag, spell):
    digest = sha256()
    for n in range(1_000_000):
        a, b = spell(n, False), spell(n, True)
        digest.update(f"{n}\t{a.capitalize()}\t{b.capitalize()}\n".encode())
    print(tag, digest.hexdigest(), flush=True)


def irish(n, cardinal):
    # Transform complete ICU text, without consulting rule names or divisors.
    if not n:
        return "náid"
    if n == 1:
        return "an chéad"
    units = {"haon":"aonú", "dó":"dóú", "trí":"tríú", "ceathair":"ceathrú",
             "cúig":"cúigiú", "sé":"séú", "seacht":"seachtú", "hocht":"ochtú",
             "naoi":"naoú", "deich":"deichiú"}
    if n % 1000 == 0:
        text = cardinal.replace("íle", "íliú")
    elif n % 100 == 0:
        text = cardinal + "ú"
    elif n % 10 == 0 and n % 100 >= 20:
        prefix, sep, decade = cardinal.rpartition(" ")
        end = {"fiche":"fichiú", "daichead":"daicheadú"}.get(decade, decade + "dú")
        text = prefix + sep + end
    else:
        prefix, marker, unit = cardinal.rpartition(" a ")
        if not marker:
            unit = cardinal.removeprefix("a ")
        last = units[unit.split()[0]]
        if unit.endswith("éag"):
            last += " déag"
        if not prefix:
            text = last
        elif n < 100:
            text = last + " is " + prefix
        else:
            text = prefix.rstrip(",") + " is " + last
    if text.startswith("dhá "):
        text = "dá " + text[4:]
    elif text.startswith(("aon", "ocht")):
        text = "t-" + text
    return "an " + text


def ordinal_words(icu, tag, numbers):
    if tag == "mk":
        yield from map(macedonian, numbers)
        return
    if tag == "ka":
        yield from map(georgian, numbers)
        return
    if tag == "nn":
        factors = list(icu.values(tag, SPELL, None, range(1000)))
        for n in numbers:
            yield nynorsk(n, factors)
        return
    if tag == "et":
        yield from map(estonian, numbers)
        return
    # Only ask ICU for the unmodified cardinal text. Work on the completed
    # string so an error in the recursive rule or choice of divisor is visible.
    first = {1:"առաջին", 2:"երկրորդ", 3:"երրորդ", 4:"չորրորդ"}
    # Cherokee uses the last word of the rendered cardinal, regardless of scale.
    cherokee_last = {"ᏐᏬ": "ᏌᏊᎯᏁ", "ᏧᏁᎳ": "ᏧᏁᎵᏁ", "ᏐᏁᎳ": "ᏐᏁᎵᏁ"}
    for n, word in zip(numbers, icu.values(tag, SPELL, None, numbers), strict=True):
        if tag == "chr":
            prefix, sep, end = word.upper().rpartition(" ")
            if n == 0:
                yield word
            elif n == 1:
                yield "ᎢᎬᏱ".lower()
            else:
                suffix = "ᏏᏁ" if end.endswith("Ꮪ") else "Ꮑ"
                yield (prefix + sep + cherokee_last.get(end, end + suffix)).lower()
        elif tag == "ga":
            yield irish(n, word)
        elif tag == "sq":
            yield albanian(word)
        elif tag == "lv":
            yield latvian(word)
        elif tag == "hy":
            stem = word[:-1] + "ն" if word.endswith("ինը") else word
            yield first.get(n, stem + "երորդ")
        elif tag in ("fa", "fa_AF"):
            prefix, sep, end = word.rpartition(" و ")
            yield prefix + sep + {"سه":"سوم", "سی":"سی\u200cام"}.get(end, end + "م")
        else:
            raise ValueError(tag)


def reference(icu, tag):
    numbers = range(1_000_000)
    digest = sha256()
    for n, word in enumerate(ordinal_words(icu, tag, numbers)):
        digest.update(f"{n}\t{word[:1].upper()}{word[1:]}\n".encode())
    print(tag, digest.hexdigest(), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=Path, help="LibreOffice program directory with ICU 78")
    parser.add_argument("--rules", type=Path, required=True, help="CLDR 49 common/rbnf")
    args = parser.parse_args()
    icu = ICU(args.program, args.rules)
    punjabi_reference(icu)
    bosnian_reference()
    paired_reference("is", icelandic)
    paired_reference("se", northern_sami)
    paired_reference("fo", faroese)
    welsh_reference()
    adlam_reference()
    hindi_latin_reference()
    kazakh_reference(icu)
    kyrgyz_reference(icu)
    jawi_reference(icu)
    for script in ("Latn", "Cyrl", "Arab"):
        azerbaijani_reference(script)
    for tag in ("chr", "et", "fa", "fa_AF", "ga", "hy", "ka", "lv", "mk", "nn", "sq"):
        reference(icu, tag)
