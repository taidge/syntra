"""Local integer RBNF supplements for incomplete number spellings.

The generator expands these with ICU. Only the resulting integer tables ship.
See tests/office/README.md for the grammar references and word choices.
"""
import re

# In a compound all components before the final ordinal are genitive.
# The multiplier of a thousand can itself contain hundreds and tens.
ESTONIAN = """%spellout-ordinal:
0: nullis;
1: esimene;
2: teine;
3: kolmas;
4: neljas;
5: viies;
6: kuues;
7: seitsmes;
8: kaheksas;
9: üheksas;
10: kümnes;
11: >%%genitive>teistkümnes;
20: <%%genitive<kümnes;
21: <%%genitive<kümne >%spellout-ordinal>;
100: sajas;
101: saja >%spellout-ordinal>;
200: <%%genitive<sajas;
201: <%%genitive<saja >%spellout-ordinal>;
1000: tuhandes;
1001: tuhande >%spellout-ordinal>;
2000: <%%genitive< tuhandes;
2001: <%%genitive< tuhande >%spellout-ordinal>;
%%genitive:
0: nulli;
1: ühe;
2: kahe;
3: kolme;
4: nelja;
5: viie;
6: kuue;
7: seitsme;
8: kaheksa;
9: üheksa;
10: kümne;
11: >%%genitive>teistkümne;
20: <%%genitive<kümne;
21: <%%genitive<kümne >%%genitive>;
100: saja;
101: saja >%%genitive>;
200: <%%genitive<saja;
201: <%%genitive<saja >%%genitive>;
"""

# Only the standalone forms 1 through 4 are irregular. The stem of
# nine changes at the end of a compound, never in the multiplier.
ARMENIAN = """%spellout-ordinal:
0: =%%ending=;
1: առաջին;
2: երկրորդ;
3: երրորդ;
4: չորրորդ;
5: =%%ending=;
"""

# The Latvian Language Agency recommends the genitive "nulles" in place
# of a nonexistent ordinal for zero. Inflect only the final component.
LATVIAN = """%spellout-ordinal:
0: nulles;
1: pirmais;
2: otrais;
3: trešais;
4: ceturtais;
5: piektais;
6: sestais;
7: septītais;
8: astotais;
9: devītais;
10: desmitais;
11: >%%spellout-prefixed>padsmitais;
20: <%%spellout-prefixed<desmitais;
21: <%%spellout-prefixed<desmit >%spellout-ordinal>;
100: simtais;
101: simt >%spellout-ordinal>;
200: <%%spellout-prefixed<simtais;
201: <%%spellout-prefixed<simt >%spellout-ordinal>;
1000: tūkstošais;
1001: tūkstoš >%spellout-ordinal>;
2000: <%%spellout-prefixed<tūkstošais;
2001: <%%spellout-prefixed<tūkstoš >%spellout-ordinal>;
10000/1000: <%spellout-cardinal-masculine< tūkstošais;
10001/1000: <%spellout-cardinal-masculine< tūkstoš >%spellout-ordinal>;
"""


def nynorsk():
    forms = ("nullte første andre tredje fjerde femte sjette sjuande åttande niande "
             "tiande ellevte tolvte trettande fjortande femtande sekstande syttande "
             "attande nittande").split()
    rules = ["%spellout-ordinal:\n"]
    for n, word in enumerate(forms):
        rules.append(f"{n}: {word};\n")
    for n, tens in enumerate("tjue tretti førti femti seksti sytti åtti nitti".split(), 2):
        rules.append(f"{n*10}: {tens.removesuffix('e')}ande;\n")
        rules.append(f"{n*10+1}: {tens}\u00ad>%spellout-ordinal>;\n")
    # Use og before a final two-digit group, not before another hundred.
    return "".join(rules) + """100: hundrede;
101: hundre og >%spellout-ordinal>;
200: <%spellout-cardinal-neuter< hundrede;
201: <%spellout-cardinal-neuter< hundre og >%spellout-ordinal>;
1000: tusende;
1001: tusen >%%last-group>;
2000: <%spellout-cardinal-neuter< tusende;
2001: <%spellout-cardinal-neuter< tusen >%%last-group>;
%%last-group:
0: og =%spellout-ordinal=;
100: =%spellout-ordinal=;
"""


def georgian(cardinal):
    # The ordinal circumfix encloses an exact multiple of a thousand,
    # otherwise just the last component. Only standalone "first" is special.
    # ICU 78 transposes two letters in eighteen. Keep the correction local
    # to ordinal words, including the multiplier in e.g. 18,000.
    result = ["%spellout-ordinal:\n0: ნულოვანი;\n1: პირველი;\n2: =%%ordinal-part=;\n",
              "%%ordinal-part:\n"]
    factors = ["%%factor:\n"]
    for base, divisor, body in cardinal:
        if base >= 1000:
            break
        if base == 18:
            body = "თვრამეტი"
        if base >= 100:
            stem = body.removesuffix(">%%hundred>")
            result.extend((f"{base}: მე{stem}ე;\n", f"{base+1}: {stem}\u00ad>%%ordinal-part>;\n"))
            factors.extend((f"{base}: {stem}ი;\n", f"{base+1}: {stem}\u00ad>%%factor>;\n"))
        elif body.endswith(">%spellout-cardinal>"):
            stem = body.removesuffix(">%spellout-cardinal>")
            result.append(f"{base}/{divisor}: {stem}>%%ordinal-part>;\n")
            factors.append(f"{base}/{divisor}: {stem}>%%factor>;\n")
        else:
            stem = body[:-1]
            result.append(f"{base}: მე{stem}ე;\n")
            factors.append(f"{base}: {body};\n")
    result.append("""1000: მეათასე;
1001: ათას >%%ordinal-part>;
2000: მე<%%factor<ათასე;
2001: <%%factor< ათას >%%ordinal-part>;
""")
    return "".join(result + factors)


def bosnian(cyrillic):
    # Keep rule names and plural syntax ASCII. Transcribe only our small
    # vocabulary, including the single letter љ in the word for thousand.
    def word(text):
        if not cyrillic:
            return text
        return text.replace("lj", "љ").translate(str.maketrans(
            "abcčćdđefghijklmnoprsštuvzž", "абцчћдђефгхијклмнопрсштувзж"))

    units = word("nula jedan dva tri četiri pet šest sedam osam devet deset jedanaest "
                 "dvanaest trinaest četrnaest petnaest šesnaest sedamnaest osamnaest devetnaest").split()
    tens = word("dvadeset trideset četrdeset pedeset šezdeset sedamdeset osamdeset devedeset").split()
    hundreds = word("sto dvjesto tristo četiristo petsto šeststo sedamsto osamsto devetsto").split()
    rules = []
    for name in ("%spellout-numbering", "%%feminine", "%spellout-ordinal"):
        ordinal = name == "%spellout-ordinal"
        small = units.copy()
        if ordinal:
            small = word("nulti prvi drugi treći četvrti peti šesti sedmi osmi").split() + [
                u + word("i") for u in units[9:]]
        if name == "%%feminine":
            small[1:3] = word("jedna dvije").split()
        rules.append(name + ":")
        rules.extend(f"{n}: {u};" for n, u in enumerate(small))
        for scale, start, items, ending in [(10, 2, tens, "i"), (100, 1, hundreds, "ti")]:
            for n, u in enumerate(items, start):
                rules.append(f"{scale*n}: {u}{word(ending) if ordinal else ''};")
                rules.append(f"{scale*n+1}: {u} >{name}>;")
        if name == "%%feminine":
            continue
        # 2–4 thousand, excluding 12–14, use the few form. The feminine
        # multiplier also applies to compounds ending in one or two.
        thousands = "<%%feminine< $(cardinal,few{" + word("hiljade") + "}other{" + word("hiljada") + "})$"
        rules.extend([
            "1000: " + word("hiljaditi" if ordinal else "hiljada") + ";",
            f"1001: {word('hiljadu')} >{name}>;",
            "2000: " + ("<%%feminine<" + word("hiljaditi") if ordinal else thousands) + ";",
            f"2001: {thousands} >{name}>;",
        ])
    return "\n".join(rules) + "\n"


def macedonian(definitions):
    # Only the last component takes the ordinal ending. The multiplier
    # before "thousand" is feminine, even in a masculine ordinal.
    small = {n: text for n, _, text in definitions["%spellout-cardinal-masculine"] if n < 100}
    first = "нулти прв втор трет четврт петти шести седми осми".split()
    hundreds = "сто двесте триста четиристотини петстотини шестотини седумстотини осумстотини деветстотини".split()
    exact = "стоти двестотен тристотен четиристотен петстотен шестотен седумстотен осумстотен деветстотен".split()
    rules = []
    for name in ("%spellout-ordinal", "%%multiplier"):
        ordinal = name == "%spellout-ordinal"
        tail = "%%ordinal-tail" if ordinal else "%%multiplier-tail"
        rules.append(name + ":")
        for n in range(20):
            if ordinal:
                word = first[n] if n < len(first) else small[n] + "ти"
            else:
                word = {1:"една", 2:"две"}.get(n, small[n])
            rules.append(f"{n}: {word};")
        for n in range(20, 100, 10):
            rules.append(f"{n}: {small[n]}{'ти' if ordinal else ''};")
            rules.append(f"{n+1}: {small[n]} и >{name}>;")
        for i, word in enumerate(hundreds, 1):
            rules.append(f"{100*i}: {exact[i-1] if ordinal else word};")
            rules.append(f"{100*i+1}: {word} >{tail}>;")
        if ordinal:
            rules.extend(["1000: илјаден;", "1001: илјада >%%ordinal-tail>;",
                          "2000: <%%multiplier< илјаден;",
                          "2001: <%%multiplier< $(cardinal,one{илјада}other{илјади})$ >%%ordinal-tail>;"])
        # Join only the final two words of each group with и.
        rules.extend([tail + ":", f"0: и ={name}=;"])
        for n in [*range(20, 100, 10), *range(100, 1000, 100)]:
            if n > 20:
                rules.append(f"{n}: и ={name}=;")
            rules.append(f"{n+1}: ={name}=;")
    return "\n".join(rules) + "\n"


def albanian(definitions):
    # A single article introduces the whole compound. Before the conjunction
    # e, drop the final schwa. Only standalone one takes the stem parë.
    rules = ["%spellout-ordinal:", "0: zero;", "1: i parë;", "2: i =%%final=;"]
    cardinal = "%spellout-cardinal-masculine"
    for name in ("%%factor", "%%final"):
        rules.append(name + ":")
        small = ("zero", "njëtë", "dytë", "tretë", "katërt", "pestë") if name == "%%final" else ()
        rules.extend(f"{n}: {word};" for n, word in enumerate(small))
        rules.append(f"{len(small)}: ={cardinal}=;")
        for n, _, body in definitions[cardinal]:
            if not 20 <= n < 1000:
                continue
            if " e " in body:
                stem = body.split(" e ")[0].removesuffix("ë")
                body = f"{stem}e>{name}>"
            elif name == "%%final":
                body += {20:"ë", 40:"ë", 100:"të"}.get(n, "")
            rules.append(f"{n}: {body};")
    rules.extend(["1000: <%%factor<mijtë;", "1001: <%%factor<mije>%%final>;"])
    return "\n".join(rules) + "\n"


def icelandic():
    # ICU has sjó for sjö and singular hundreds after plural factors.
    # Use neuter multipliers, masculine final labels and spaced components.
    numbers = "núll einn tveir þrír fjórir fimm sex sjö átta níu tíu ellefu tólf þrettán fjórtán fimmtán sextán sautján átján nítján".split()
    tens = "tuttugu þrjátíu fjörutíu fimmtíu sextíu sjötíu áttatíu níutíu".split()
    ordinals = "núllti fyrsti annar þriðji fjórði fimmti sjötti sjöundi áttundi níundi tíundi ellefti tólfti".split()
    ordinals.extend(word + "di" for word in numbers[13:])
    decades = "tuttugasti þrítugasti fertugasti fimmtugasti sextugasti sjötugasti áttugasti nítugasti".split()
    rules = []

    def group(name, units, multiples, tail, suffix=""):
        rules.append(name + ":")
        rules.extend(f"{n}: {word};" for n, word in enumerate(units))
        for n, word in enumerate(multiples, 2):
            rules.extend([f"{n}0: {word};", f"{n}1: {word} og >{name}>;"])
        for n, stem in [(100, "hundrað"), (200, "<%%factor< hundruð")]:
            rules.extend([f"{n}: {stem}{suffix};", f"{n+1}: {stem}>{tail}>;"])
        if name != "%%factor":
            rules.append(f"1000: þúsund{suffix};")
            if suffix:
                rules.append("1001: þúsund>%%ordinal-tail>;")
            rules.extend([f"{1020 if suffix else 1001}: eitt þúsund>{tail}>;",
                          f"2000: <%%factor< þúsund{suffix};", f"2001: <%%factor< þúsund>{tail}>;"])

        # Before 1..19 the previous hundred or thousand also inflects.
        # A non-round remainder already has its own conjunction.
        prefix = suffix or "'"  # Escape the leading space in ICU rules.
        rules.extend([tail + ":", f"0: {prefix} og ={name}=;"])
        hundreds = () if name == "%%factor" else range(100, 1000, 100)
        for n in (*range(20, 100, 10), *hundreds):
            rules.extend([f"{n}: ' og ={name}=;", f"{n+1}: ' ={name}=;"])

    group("%spellout-numbering", numbers, tens, "%%tail")
    group("%spellout-ordinal", ordinals, decades, "%%ordinal-tail", "asti")
    group("%%factor", ["núll", "eitt", "tvö", "þrjú", "fjögur", *numbers[5:]], tens, "%%factor-tail")
    return "\n".join(rules) + "\n"


def northern_sami():
    # Keep ICU's optional line breaks inside joined compounds. Only the
    # final component is ordinal. No multiplier for one hundred/thousand.
    rules = []
    for name, small, ten, teen, hundred, thousand in (
        ("%spellout-numbering", "nolla okta guokte golbma njeallje vihtta guhtta čieža gávcci ovcci",
         "logi", "lohkái", "čuođi", "duhát"),
        ("%spellout-ordinal", "nolla vuosttaš nubbi goalmmát njealját viđát guđát čihččet gávccát ovccát",
         "logát", "logát", "čuođát", "duháhat"),
    ):
        rules.append(name + ":")
        rules.extend(f"{n}: {word};" for n, word in enumerate(small.split()))
        rules.extend([f"10: {ten};", f"11: >%spellout-numbering>\u00adnuppe\u00ad{teen};",
                      f"20: <%spellout-numbering<\u00ad{ten};",
                      f"21: <%spellout-numbering<\u00adlogi\u00ad>{name}>;"])
        for base, unit, last, gap in [(100, "čuođi", hundred, "\u00ad"), (1000, "duhát", thousand, " ")]:
            for scale, prefix in [(base, ""), (2*base, "<%spellout-numbering<\u00ad")]:
                rules.extend([f"{scale}: {prefix}{last};", f"{scale+1}: {prefix}{unit}{gap}>{name}>;"])
    return "\n".join(rules) + "\n"


def irish(definitions):
    # An Caighdeán Oifigiúil §9.5.2–3. Below 100 the ordinal unit
    # precedes the decade. Above 100 the last component comes last.
    units = "aonú dóú tríú ceathrú cúigiú séú seachtú ochtú naoú".split()
    decades = "fiche tríocha daichead caoga seasca seachtó ochtó nócha".split()
    endings = "fichiú tríochadú daicheadú caogadú seascadú seachtódú ochtódú nóchadú".split()
    rules = ["%spellout-ordinal:", "0: náid;", "1: an chéad;", "2: an =%%front=;",
             "10: an deichiú;", "11: an >%%front> déag;"]
    for n, (word, end) in enumerate(zip(decades, endings, strict=True), 2):
        prefix = "t-" if n == 8 else ""
        rules.extend([f"{n}0: an {prefix}{end};", f"{n}1: an >%%front> is {word};"])
    rules.extend(["100: an <%%initial-hundreds<ú;", "101: an <%%initial-hundreds<>%%after-hundred>;",
                  "1000: an <%%last-thousands<;", "1001: an <%%initial-thousands<>%%after-thousand>;",
                  "%%front:"])
    for n, word in enumerate(units, 1):
        rules.append(f"{n}: {'t-' if n in (1,8) else ''}{word};")
    rules.append("%%unit:")
    rules.extend(f"{n}: {word};" for n, word in enumerate(units, 1))
    rules.extend(["10: deichiú;", "11: >%%unit> déag;"])
    rules.extend(["%%after-hundred:", "0: ' is =%%unit=;", "20: ' =%%tail=;",
                  "%%after-thousand:", "0: ' is =%%unit=;", "20: , =%%tail=;",
                  "%%tail:"])
    for n, (word, end) in enumerate(zip(decades, endings, strict=True), 2):
        rules.extend([f"{n}0: {end};", f"{n}1: {word} is >%%unit>;"])
    rules.extend(["100: <%%hundreds<ú;", "101: <%%hundreds<>%%after-hundred>;"])

    # The article changes only the first multiplier. Keep the ICU
    # mutations in the remaining groups, including mhíle and dhéag.
    rules.append("%%initial-hundreds:")
    for n, _, word in definitions["%%hundreds"]:
        rules.append(f"{n}: {word.replace('dhá', 'dá').replace('ocht', 't-ocht')};")
    rules.extend(["%%initial-factor:", "1: t-aon;", "2: dá;", "3: =%%spellout-cardinal-prefixpart=;",
                  "8: t-ocht;", "9: =%%spellout-cardinal-prefixpart=;", "11: >%%initial-factor>;",
                  "20: =%%spellout-cardinal-prefixpart=;", "80: t-=%%spellout-cardinal-prefixpart=;",
                  "90: =%%spellout-cardinal-prefixpart=;"])
    for kind, suffix in [("initial", ""), ("last", "-ordinal")]:
        single = "míliú" if suffix else "míle"
        rules.extend([f"%%{kind}-thousands:", f"1: {single};",
                      f"2: =%%initial-factor= =%%thousandp{suffix}=;",
                      f"100: <%%initial-hundreds<>%%is-thousands{suffix}>;"])
    # Exact thousands inflect the scale word, never its multiplier.
    scales = ("thousand", "thousandp", "thousands", "is-thousands")
    reference = re.compile(r"%%(?:" + "|".join(scales) + r")(?=[=>])")
    for group in scales:
        rules.append(f"%%{group}-ordinal:")
        for n, _, body in definitions["%%" + group]:
            body = body.replace("íle", "íliú")
            body = reference.sub(r"\g<0>-ordinal", body)
            rules.append(f"{n}: " + ("'" if body.startswith(" ") else "") + body + ";")
    return "\n".join(rules) + "\n"


WELSH_DIGITS = """%digits-ordinal:
0: =#,##0=;
1: =#,##0=af;
2: =#,##0=il;
3: =#,##0=ydd;
5: =#,##0=ed;
7: =#,##0=fed;
10: =#,##0=>%%suffix>;
%%suffix:
0: fed;
3: ydd;
5: ed;
7: fed;
"""


def welsh():
    # Modern decimal forms. The final multiplier before mil is feminine,
    # while the multiplier of cant is masculine, even in the thousands.
    tens = ["un deg", "dau ddeg", *(n + " deg" for n in "tri pedwar pum chwe saith wyth naw".split())]
    hundreds = ["cant", "dau gant", "tri chant", "pedwar cant", "pum cant",
                "chwe chant", "saith cant", "wyth cant", "naw cant"]
    rules = []
    for name, units, suffix in [
        ("%spellout-numbering", "dim un dau tri pedwar pump chwech saith wyth naw deg".split(), ""),
        ("%spellout-ordinal", "dim cyntaf ail trydydd pedwerydd pumed chweched seithfed wythfed nawfed degfed".split(), "fed"),
        ("%%factor", ["dim", "un fil", "dwy fil", *(n + " mil" for n in "tair pedair pum chwe saith wyth naw deg".split())], " mil"),
    ]:
        tail = "%%" + name.lstrip("%") + "-tail"
        rules.append(name + ":")
        rules.extend(f"{n}: {word};" for n, word in enumerate(units))
        if suffix == "fed":
            units[1:3] = ["unfed", "eilfed"]
        for i, stem in enumerate(tens, 1):
            if i > 1:
                rules.append(f"{i}0: {stem}{suffix};")
            rules.append(f"{i}1: {stem} >{tail if suffix == 'fed' else name}>;")
        for i, stem in enumerate(hundreds, 1):
            exact = stem if not suffix else stem[:-1] + suffix
            rules.extend([f"{i}00: {exact};", f"{i}01: {stem} >{tail}-joined>;"])
        if name != "%%factor":
            rules.extend([f"1000: mil{suffix};", f"1001: mil >{tail}-joined>;",
                          f"2000: <%%factor<{suffix};", f"2001: <%%factor< >{tail}-joined>;"])
        if suffix == "fed":
            rules.extend([tail + ":", f"1: {units[1]};", f"2: {units[2]};", "3: =%spellout-ordinal=;"])
        rules.append(tail + "-joined:")
        for i, word in enumerate(units[1:], 1):
            # ac before a vowel, otherwise a with aspirate mutation.
            if word[0] in "aeiouwy":
                word = "ac " + word
            else:
                if word.startswith(("p", "t")):
                    word = word[0] + "h" + word[1:]
                word = "a " + word
            rules.append(f"{i}: {word};")
        rules.append(f"11: ={name}=;")
    return "\n".join(rules) + "\n"


def faroese():
    # The units-first system writes compounds below 100 as one word.
    # Masculine counters use neuter multipliers before hundred/thousand.
    small = "null ein tveir tríggir fýra fimm seks sjey átta níggju tíggju ellivu tólv trettan fjúrtan fimtan sekstan seytjan átjan nítjan".split()
    tens = "tjúgu tretivu fjøruti hálvtrýss trýss hálvfjerðs fýrs hálvfems".split()
    ordinals = "null fyrsti annar triði fjórði fimti sætti sjeyndi áttandi níggjundi tíggjundi ellivti tólvti trettandi fjúrtandi fimtandi sekstandi seytjandi átjandi nítjandi".split()
    decades = ["tjúgundi", "tretivundi", "fjørutindi", *(word + "instjúgundi" for word in tens[3:])]
    rules = []
    for name, words, multiples in [
        ("%spellout-numbering", small, tens),
        ("%%factor", ["null", "eitt", "tvey", "trý", "=%spellout-numbering="], []),
        ("%spellout-ordinal", ordinals, decades),
    ]:
        rules.append(name + ":")
        rules.extend(f"{i}: {word};" for i, word in enumerate(words))
        for i, word in enumerate(multiples, 2):
            rules.extend([f"{i}0: {word};", f"{i}1: >%%unit>og{word};"])
        if name == "%spellout-ordinal":
            rules.extend(["100: hundrandi;", "101: hundr>%%ending>;",
                          "200: <%%factor< hundrandi;", "201: <%%factor< hundr>%%ending>;",
                          "1000: túsundi;", "1001: túsund>%%thousand-ending>;",
                          "2000: <%%factor< túsundi;", "2001: <%%factor< túsund>%%thousand-ending>;",
                          "%%ending:", "0: andi og =%spellout-ordinal=;", "20: að =%spellout-ordinal=;",
                          "%%thousand-ending:", "0: i og =%spellout-ordinal=;", "20: ' =%spellout-ordinal=;"])
        else:
            rules.extend(["100: hundrað;", f"101: hundrað og >{name}>;",
                          "200: <%%factor< hundrað;", f"201: <%%factor< hundrað og >{name}>;"])
            if name == "%spellout-numbering":
                rules.extend(["1000: túsund;", "1001: túsund>%%rest>;",
                              "2000: <%%factor< túsund;", "2001: <%%factor< túsund>%%rest>;",
                              "%%rest:", "0: ' og =%spellout-numbering=;", "100: ' =%spellout-numbering=;"])
    rules.extend(["%%unit:", "1: ein;", "2: =%%factor=;"])
    return "\n".join(rules) + "\n"


def turkic_words(forms, harmony, consonants, *, compound_one=False, alphabet=None, written=None, irregular=None):
    # Only the final component receives the ordinal ending. A multiplier
    # stays cardinal, including the hundreds inside a thousands multiplier.
    rules = []
    for name in ("%spellout-numbering", "%spellout-ordinal"):
        rules.append(name + ":")
        for n, stem in forms.items():
            ending = ""
            if name == "%spellout-ordinal":
                v = next(harmony[c] for c in reversed(stem) if c in harmony)
                ending = ("" if stem[-1] in harmony else v) + consonants + v
            if alphabet:
                # Arabic spelling omits some vowels needed for suffix selection.
                stem = written[n] if written else stem.translate(alphabet)
                ending = ending.translate(alphabet)
            text = stem + ending
            if ending and irregular and n in irregular:
                text = irregular[n]
            rules.append(f"{n}: {text};")
            if n >= 10:
                prefix = "<%spellout-numbering< " if compound_one and n >= 100 else ""
                rules.append(f"{n+1}: {prefix}{stem} >{name}>;")
            if n >= 100:
                rules.append(f"{2*n}: <%spellout-numbering< {text};")
                rules.append(f"{2*n+1}: <%spellout-numbering< {stem} >{name}>;")
    return "\n".join(rules) + "\n"


def decimal_stems(units, tens, hundred, thousand):
    forms = dict(enumerate(units.split()))
    forms.update({10 * n: text for n, text in enumerate(tens.split(), 1)})
    forms.update({100: hundred, 1000: thousand})
    return forms


def azerbaijani(tag, digits=False):
    alphabet = written = None
    if tag.startswith("az_Cyrl"):
        alphabet = str.maketrans("abcçdeəfgğhxıijkqlmnoöprsştuüvyz",
                                 "абҹчдеәфҝғһхыижкглмноөпрсштуүвјз")
    elif tag.startswith("az_Arab"):
        alphabet = str.maketrans("cnıiuü", "جنییوو")
        written = decimal_stems("صیفیر بیر ایکی اوچ دؤرد بئش آلتی یئددی سککیز دوققوز",
                                "اون ایییرمی اوتوز قیرخ اللی آلتمیش یئتمیش سکسن دوخسان", "یوز", "مین")
    forms = decimal_stems("sıfır bir iki üç dörd beş altı yeddi səkkiz doqquz",
                          "on iyirmi otuz qırx əlli altmış yetmiş səksən doxsan", "yüz", "min")
    harmony = dict(zip("aıeəiouöü", "ııiiiuuüü", strict=True))
    if digits:
        forms.update({1_000_000: "milyon", 1_000_000_000: "milyard"})
        rules = ["%digits-ordinal:", "0: =#,##0=-=%%ending=;", "%%ending:"]
        for n, stem in forms.items():
            v = next(harmony[c] for c in reversed(stem) if c in harmony)
            suffix = "c" + v
            rules.append(f"{n}: {suffix.translate(alphabet) if alphabet else suffix};")
            if n >= 10:
                rules.append(f"{n+1}: >%%ending>;")
        return "\n".join(rules) + "\n"
    return turkic_words(forms, harmony, "nc", alphabet=alphabet, written=written)


def kazakh(tag):
    forms = decimal_stems("нөл бір екі үш төрт бес алты жеті сегіз тоғыз",
                          "он жиырма отыз қырық елу алпыс жетпіс сексен тоқсан", "жүз", "мың")
    # Final у in елу is a glide. The preceding е determines harmony.
    harmony = dict(zip("аыоеіөү", "ыыыіііі", strict=True))
    alphabet = written = None
    irregular = {20: "жиырмасыншы", 40: "қырқыншы"}
    if tag.startswith("kk_Arab"):
        alphabet = str.maketrans("ншыі", "نشىى")
        written = decimal_stems("ءنول ءبىر ەكى ءۇش ءتورت بەس التى جەتى سەگىز توعىز",
                                "ون جيىرما وتىز قىرىق ەلۋ الپىس جەتپىس سەكسەن توقسان", "ءجۇز", "مىڭ")
        irregular = {20: "جيىرماسىنشى", 40: "قىرقىنشى"}
    return turkic_words(forms, harmony, "нш", alphabet=alphabet, written=written, irregular=irregular)


def kyrgyz(tag):
    forms = decimal_stems("нөл бир эки үч төрт беш алты жети сегиз тогуз",
                          "он жыйырма отуз кырк элүү алтымыш жетимиш сексен токсон", "жүз", "миң")
    harmony = dict(zip("аыеэиоөуү", "ыыиииуүуү", strict=True))
    alphabet = written = None
    if tag == "ky_Latn":
        # BGN/PCGN with ï for ы, distinct from й.
        alphabet = dict(zip("абгдежзийклмноөрстуүыэ", "abgdejziyklmnoörstuüïe", strict=True))
        alphabet.update({"ң": "ng", "ч": "ch", "ш": "sh"})
        alphabet = str.maketrans(alphabet)
    elif tag.startswith("ky_Arab"):
        # Front vowels select ك/گ, back vowels ق/ع. Only roots with no
        # other front-vowel cue need hamza on the first и.
        alphabet = str.maketrans("абгдежзийклмнңоөрстуүчыэш", "ابگدەجزىيكلمنڭوۅرستۇۉچىەش")
        written = {}
        for n, stem in forms.items():
            if any(c in "аыоу" for c in stem):
                stem = stem.replace("к", "ق").replace("г", "ع")
            if n in (1, 1000):
                stem = stem.replace("и", "ئ", 1)
            written[n] = stem.translate(alphabet)
    return turkic_words(forms, harmony, "нч", compound_one=True, alphabet=alphabet, written=written)


def adlam(definitions):
    # Keep the CLDR Fula vocabulary and class selection. A doubled vowel
    # takes a length mark, whereas the two vowels of goʼo stay separate.
    letters = dict(zip("aɓcdeɗgijlmnoprstuwz", "𞤢𞤩𞤷𞤣𞤫𞤯𞤺𞤭𞤶𞤤𞤥𞤲𞤮𞤨𞤪𞤧𞤼𞤵𞤱𞥁", strict=True))
    letters.update({"ʼ": "", " ": " ", "ee": "𞤫𞥅", "oo": "𞤮𞥅", "pp": "𞤨𞥆"})

    def convert(body):
        tokens = re.findall(r"[<>]%[\w-]+[<>]|ee|oo|pp|.", body)
        return "".join(t if t[0] in "<>" else letters[t] for t in tokens)

    rules = ["%spellout-numbering:", "0: =%spellout-cardinal=;"]
    for name in ("%spellout-cardinal", "%spellout-ordinal"):
        rules.append(name + ":")
        for n, _, body in definitions[name]:
            rules.append(f"{n}: {convert(body)};")
    return "\n".join(rules) + "\n"


# Shahmukhi forms for CLDR pa's irregular numbers below one hundred.
SHAHMUKHI = """
صفر اک دو تن چار پنج چھے ست اٹھ نو
دس گیاراں باراں تیراں چوداں پندراں سولاں ستاراں اٹھاراں انی
ویہہ اکی بائی تئی چووی پچی چھبی ستائی اٹھائی انتی
تیہہ اکتی بتی تیتی چونتی پینتی چھتی سینتی اٹھتی انتالی
چالی اکتالی بیالی ترتالی چتالی پنتالی چھیالی سنتالی اٹھتالی اننجا
پنجاہ اکونجا بونجا ترونجا چرنجا پچونجا چھپنجا ستونجا اٹھونجا اناہٹھ
سٹھ اکاہٹھ باہٹھ ترہٹھ چوہٹھ پینہٹھ چھیاہٹھ ستاہٹھ اٹھاہٹھ انہتر
ستر اکہتر بہتر تہتر چوہتر پنجھتر چھہتر ستتر اٹھتر اناسی
اسی اکاسی بیاسی تراسی چراسی پچاسی چھیاسی ستاسی اٹھاسی انانوے
نبے اکانوے بانوے ترانوے چرانوے پچانوے چھیانوے ستانوے اٹھانوے نڑنانوے
""".split()


def shahmukhi():
    rules = []
    for name in ("%spellout-numbering", "%%stem"):
        rules.append(name + ":")
        for n, word in zip(range(100), SHAHMUKHI, strict=True):
            if name == "%%stem":
                if 11 <= n <= 18:
                    word = word.removesuffix("اں")
                    if n not in (14, 15):
                        word += "ھ"
                elif n == 49 or 51 <= n <= 58:
                    word = word.removesuffix("ا")
                elif n == 89 or 91 <= n <= 99:
                    word = word.removesuffix("وے")
            rules.append(f"{n}: {word};")
        for n, scale in [(100, "سو"), (1000, "ہزار"), (100000, "لکھ")]:
            rules.append(f"{n}: <%spellout-numbering< {scale}[ >>];")
    rules.extend(["%spellout-ordinal:", "0: صفرواں;", "1: پہلا;", "2: دوجا;",
                  "3: تیجا;", "4: چوتھا;", "5: =%%stem=واں;"])
    return "\n".join(rules) + "\n"


def jawi():
    # In an ordinal only the leading component takes the prefix. Keep the
    # special first and the spelling changes in fourth, fifth and sixth.
    rules = []
    for name, initial, units in [
        ("%spellout-numbering", "س", "صفر ساتو دوا تيݢ امڤت ليم انم توجوه لاڤن سمبيلن"),
        ("%spellout-ordinal", "کس", "کصفر ڤرتام کدوا کتيݢ کأمڤت کليما کأنم کتوجوه کلاڤن کسمبيلن"),
    ]:
        rules.append(name + ":")
        rules.extend(f"{n}: {form};" for n, form in enumerate(units.split()))
        rules.extend([f"10: {initial}ڤولوه;", f"11: {initial}بلس;", f"12: >{name}> بلس;"])
        for scale, word in [(10, "ڤولوه"), (100, "راتوس"), (1000, "ريبو")]:
            if scale > 10:
                rules.append(f"{scale}: {initial}{word}[ >%spellout-numbering>];")
            rules.append(f"{2*scale}: <{name}< {word}[ >%spellout-numbering>];")
    return "\n".join(rules) + "\n"


LOCAL_DIGITS = {
    "az": lambda tag: azerbaijani(tag, digits=True),
    "cy": lambda tag: WELSH_DIGITS,
    "kk_Arab": lambda tag: "%digits-ordinal:\n0: =#,##0=-$(ordinal,many{شى}other{ءشى})$;\n",
    "ky": lambda tag: "%digits-ordinal:\n0: =#,##0=-;\n",
    "pa_Arab": lambda tag: "%digits-ordinal:\n0: =#,##,##0=واں;\n",
    "ms_Arab": lambda tag: "%digits-ordinal:\n0: ک-=#,##0=;\n",
}
LOCAL_BOOKS = {
    "az": azerbaijani,
    "az_Arab": azerbaijani,
    "az_Arab_IR": azerbaijani,
    "az_Arab_IQ": azerbaijani,
    "bs": lambda tag: bosnian(tag.startswith("bs_Cyrl")),
    "cy": lambda tag: welsh(),
    "fo": lambda tag: faroese(),
    "is": lambda tag: icelandic(),
    "kk": kazakh,
    "ky": kyrgyz,
    "ky_Latn": kyrgyz,
    "ky_Arab": kyrgyz,
    "ky_Arab_CN": kyrgyz,
    "pa_Arab": lambda tag: shahmukhi(),
    "ms_Arab": lambda tag: jawi(),
    "se": lambda tag: northern_sami(),
}
LANGUAGES = {"chr", "et", "fa", "ga", "hy", "lv", "nn", "ka", "mk", "sq"}


def cherokee(cardinal):
    # The standalone first differs from the final unit in 21st or 101st.
    rules = ["%spellout-ordinal:", "0: =%spellout-numbering=;", "1: ᎢᎬᏱ;",
             "2: =%%ordinal-tail=;", "%%ordinal-tail:"]
    for n, _, word in cardinal:
        if n == 1:
            text = "ᏌᏊᎯᏁ"
        elif n in (8, 9):
            text = word[:-1] + "ᎵᏁ"
        elif 11 <= n <= 19:
            text = word + "ᏏᏁ"
        elif 20 <= n < 100:
            text = word.replace(">%%spellout-tens>", ">%%ordinal-unit>")
        elif word.endswith(">%spellout-numbering>"):
            text = word.replace(">%spellout-numbering>", ">%%ordinal-tail>")
        else:
            text = word + "Ꮑ"
        rules.append(f"{n}: {text};")
    rules.extend(["%%ordinal-unit:", "0: ᎯᏁ;", "1: ' =%%ordinal-tail=;"])
    return "\n".join(rules).lower() + "\n"


def supplement(lang, definitions):
    if lang == "chr":
        return cherokee(definitions["%spellout-numbering"])
    if lang == "ga":
        return irish(definitions)
    if lang == "sq":
        return albanian(definitions)
    if lang == "mk":
        return macedonian(definitions)
    if lang == "lv":
        return LATVIAN
    if lang == "nn":
        return nynorsk()
    cardinal = definitions["%spellout-cardinal"]
    if lang == "ka":
        return georgian(cardinal)
    if lang == "et":
        return ESTONIAN
    if lang == "hy":
        header, tail, suffix = ARMENIAN + "%%ending:\n", ">%%ending>", "երորդ"
        irregular = {9: "իններորդ"}
    elif lang == "fa":
        # Use the short form, retaining the half-space in thirtieth.
        header, tail, suffix = "%spellout-ordinal:\n", ">%spellout-ordinal>", "م"
        irregular = {3: "سوم", 30: "سی\u200cام"}
    else:
        raise ValueError(lang)
    # Reuse the exact regional spelling (notably fa_AF) and separators.
    # A quotient stays cardinal, only a remainder receives the new ending.
    rules = []
    for base, _, body in cardinal:
        if body.endswith(">%spellout-cardinal>"):
            text = body.removesuffix(">%spellout-cardinal>") + tail
        else:
            text = irregular.get(base, body + suffix)
        rules.append(f"{base}: {text};\n")
    return header + "".join(rules)
