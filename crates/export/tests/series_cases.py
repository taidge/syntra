"""Compare live chart links, the underlying cells and the exported cache."""


def check(book, stem, *, browser=False):
    named = stem != "linked-series"
    indexed = stem == "index-series"
    dynamic = indexed or stem == "dynamic-series"
    browser = browser or dynamic
    owner = "Q1's Data" if browser else "Q2's Net"
    sheet = "'" + owner.replace("'", "''") + "'!"
    assert book.sheetnames == (["Report",owner,"Places"] if browser else ["Report","Places",owner])
    report, labels, data = book["Report"], book["Places"], book[owner]
    plot, = report._charts
    assert (plot.anchor._from.col,plot.anchor._from.row) == (1,1)
    if named:
        expected = {
            (None,"Amounts"): sheet + "$C$2:$C$4",
            (None,"Regions"): "'Places'!$A$2:$A$4",
            (owner,"Amounts"): sheet + "$D$2:$D$4",
            ("Report","DisplayName"): sheet + "$C$1",
        }
        if dynamic:
            expected.update({
                (None,"Amounts"): f"OFFSET({sheet}$C$2,0,0,COUNT({sheet}$C$2:$C$8),1)",
                (None,"Regions"): "'Places'!$A$2:$A$3,'Places'!$A$7",
                (owner,"Amounts"): f"{sheet}$D$2:$D$3,{sheet}$D$7",
            })
            assert labels["A4"].value == "Skipped" and data["D4"].value == 96
        if indexed:
            expected.update({
                (None,"Amounts"): f"{sheet}$C$2:INDEX({sheet}$C$2:$C$8,COUNT('Places'!$B$2:$B$8))",
                (None,"Regions"): f"'Places'!$A$2:$A$3,{sheet}$F$7",
                (owner,"Amounts"): f"{sheet}$D$2:$D$3,'Places'!$C$7",
            })
            assert [labels[f"B{i}"].value for i in range(2,9)] == [1,1,1,None,None,None,None]
            assert labels["A7"].value == "Wrong tab" and data["D7"].value == 48
        observed = {(None,n): d.attr_text for n,d in book.defined_names.items()}
        for tab in book.worksheets:
            observed.update({(tab.title,n): d.attr_text for n,d in tab.defined_names.items()})
        assert observed == expected, observed
    categories = ["East","Central","South"] if browser else ["East","North","West"]
    columns = [("C","Revenue",[10,20,5] if browser else [10,15,20]),
               ("D","Returns",[1,7.5,3] if browser else [1,8,2])]
    if dynamic:
        columns[0] = ("C","Revenue",[10,20,17])
    for index,(series,(col,title,values)) in enumerate(zip(plot.series,columns,strict=True)):
        assert series.idx == series.order == index
        expected_title = "'Report'!DisplayName" if named and not index else sheet + col + "1"
        expected_values = (sheet if index else "[0]!") + "Amounts" if named else sheet+col+"2:"+col+"4"
        assert series.tx.strRef.f == expected_title
        assert series.val.numRef.f == expected_values
        assert series.cat.strRef.f == ("[0]!Regions" if named else "'Places'!A2:A4")
        last_label = data["F7"] if indexed else labels["A7" if dynamic else "A4"]
        last_value = labels["C7"] if indexed and index else data[col+("7" if dynamic and index else "4")]
        for cache, points, cells in [
            (series.tx.strRef.strCache, [title], [data[col+"1"].value]),
            (series.cat.strRef.strCache, categories, [labels["A2"].value,labels["A3"].value,last_label.value]),
            (series.val.numRef.numCache, values, [data[col+"2"].value,data[col+"3"].value,last_value.value]),
        ]:
            assert cells == points and cache.ptCount == len(points)
            assert [(p.idx, p.v) for p in cache.pt] == list(enumerate(points))


def check_calc(item):
    from office_comparison import Comparison
    mode = item["mode"]
    check = Comparison(file=mode+".xlsx", sha256=item["sha256"], sheet="Report", chart=1)
    opened, changed = check.at(stage="opened"), check.at(stage="changed")
    edited = mode.endswith("-edited")
    if mode.startswith(("dynamic-series","index-series")):
        if mode.startswith("index-series"):
            changed.at(sheet="Places", cell="B2:B5").expect(
                "markers", item["markers"], [1,1,1,1] if edited else [1,1,1,0], axes=("index",))
        changed.expect("inputs", item["changed_inputs"], ["Adjusted",31,-4.5,"Other"], axes=("index",))
        initial = dict(series=["Revenue" if edited else "Sales","Returns"],
                       categories=["East","Central" if edited else "West","South"],
                       values=[[10,1],[20,7.5 if edited else 2],[17 if edited else None,3]])
        after = dict(series=["Adjusted","Returns"],categories=["East","Other","South"],
                     values=[[10,1],[20,-4.5],[17 if edited else 31,3]] + ([[31,None]] if edited else []))
        # A detached provider may retain the exact saved caches after the source edits.
        cached = initial if edited else {**initial,"values":[[10,1],[20,2],[5,3]]}
        matches = item["chart"] != cached or (initial == cached and item["changed_chart"] != cached)
        opened.chart(item["chart"], initial if matches else cached)
        changed.chart(item["changed_chart"], after if matches else cached)
        return dict(result="matched" if matches else "diverged",expected=initial,
                    expected_edit=after,observed=item["chart"],after_edit=item["changed_chart"])
    names = ["Revenue" if edited else "Sales", "Returns"]
    labels = ["East","North","West"] if edited else ["East","West","South"]
    expected = [[10,1],[15,8],[20,2]] if edited else [[10,1],[20,2],[5,3]]
    # Only the two named cases may resolve both series to the local name.
    shadow = [[v,v] for _,v in expected]
    mismatch = mode in {"named-series-last","named-series-edited"} and item["chart"].get("values") == shadow
    values = shadow if mismatch else [row.copy() for row in expected]
    opened.chart(item["chart"], dict(series=names,categories=labels,values=values))
    labels[1], names[0] = "Other", "Adjusted"
    values[1] = [-4.5 if mismatch else expected[1][0], -4.5]
    changed.chart(item["changed_chart"], dict(series=names,categories=labels,values=values))
    return dict(result="diverged" if mismatch else "matched", expected=expected,
                observed=item["chart"]["values"], after_edit=item["changed_chart"]["values"])
