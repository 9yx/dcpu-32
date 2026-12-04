use dcpu32_gpi::Exports;

#[test]
#[ignore = "requires GPI_MODULE_DIR with original OS/2 1.10 (4.99) PMGPI.DLL and PMGRE.DLL"]
fn original_modules_resolve_every_named_export() {
    let dir = std::path::PathBuf::from(std::env::var_os("GPI_MODULE_DIR").unwrap());
    for (name, table) in [
        ("PMGPI", include_str!("../../gpi-exports.tsv")),
        ("PMGRE", include_str!("../../pmgre-exports.tsv")),
    ] {
        let bytes = std::fs::read(dir.join(format!("{name}.DLL"))).unwrap();
        let exports = Exports::open(&bytes).unwrap();
        assert_eq!(exports.module, name.as_bytes());
        for row in table.lines().skip(1) {
            let mut fields = row.split('\t');
            let ordinal = fields.next().unwrap().parse().unwrap();
            let symbol = fields.next().unwrap();
            let entry = exports.named_entry(symbol.as_bytes()).unwrap().unwrap();
            assert_eq!(entry.ordinal, ordinal);
            match (name, symbol) {
                ("PMGPI", "GPISETCHARDIRECTION" | "GPISETCHARANGLE" | "GPISETCHARMODE" | "GPISETCHARSHEAR" | "GPISETCHARBOX" | "GPISETLINEJOIN" | "GPISETLINETYPE") => {
                    let (start, fixup) = match symbol {
                        "GPISETLINEJOIN" => (0xc33e, 0xc395),
                        "GPISETLINETYPE" => (0xbe8d, 0xbee3),
                        "GPISETCHARBOX" => (0xa994, 0xa9e1),
                        "GPISETCHARANGLE" => (0xaac9, 0xab43),
                        "GPISETCHARSHEAR" => (0xac2b, 0xaca5),
                        "GPISETCHARMODE" => (0xaead, 0xaf04),
                        _ => (0xad7d, 0xadd5),
                    };
                    assert_eq!((entry.segment, entry.offset), (4, start));
                    assert_eq!(
                        exports.far_import(4, fixup),
                        Ok(Some((b"PMGRE".as_slice(), 17)))
                    );
                }
                ("PMGPI", "GPIREALIZECOLORTABLE" | "GPIUNREALIZECOLORTABLE" | "GPICLOSEFIGURE") => {
                    let (segment, fixup) = match symbol {
                        "GPIREALIZECOLORTABLE" => (3, 0x3b95),
                        "GPIUNREALIZECOLORTABLE" => (3, 0x3c09),
                        _ => (4, 0x7f8c),
                    };
                    assert_eq!(entry.segment, segment);
                    assert_eq!(exports.far_import(u16::from(segment), fixup), Ok(Some((b"PMGRE".as_slice(), 13))));
                }
                ("PMGPI", "GPISETCOLOR" | "GPISETBACKCOLOR") => {
                    let fixup = if symbol == "GPISETCOLOR" { 0xb623 } else { 0xb757 };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 16))));
                }
                ("PMGPI", "GPISETMIX" | "GPISETBACKMIX") => {
                    let fixup = if symbol == "GPISETMIX" { 0xb886 } else { 0xb9ab };
                    assert_eq!(entry.segment, 4);
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 16))));
                }
                ("PMGPI", "GPILINE" | "GPIPOLYLINE" | "GPIPOLYSPLINE") => {
                    let fixup = match symbol {
                        "GPILINE" => 0x86b3,
                        "GPIPOLYLINE" => 0x8d50,
                        _ => 0x8edd,
                    };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 15))));
                }
                ("PMGPI", "GPIMARKER" | "GPIPOLYMARKER") => {
                    let (move_fixup, draw_fixup) = if symbol == "GPIMARKER" {
                        (0x8743, 0x875f)
                    } else {
                        (0x8df6, 0x8e23)
                    };
                    assert_eq!(exports.far_import(4, move_fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                    assert_eq!(exports.far_import(4, draw_fixup), Ok(Some((b"PMGRE".as_slice(), 15))));
                }
                ("PMGPI", "GPISETMARKER" | "GPISETMARKERBOX") => {
                    let fixup = if symbol == "GPISETMARKER" { 0xc5ff } else { 0xc733 };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 17))));
                }
                ("PMGPI", "GPISETARCPARAMS") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0xbabd));
                    assert_eq!(exports.far_import(4, 0xbae0), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPIPOINTARC") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x8ada));
                    assert_eq!(exports.far_import(4, 0x8afd), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "DEVQUERYDEVICENAMES") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x12c0));
                    assert_eq!(exports.far_import(3, 0x12f2), Ok(Some((b"PMGRE".as_slice(), 18))));
                }
                ("PMGPI", "GPIMOVE" | "GPISETCURRENTPOSITION") => {
                    let fixup = if symbol == "GPIMOVE" { 0xbd19 } else { 0xbc32 };
                    assert_eq!(entry.segment, 4);
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPISETDRAWCONTROL") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x3c82));
                    for (offset, ordinal) in [(0x3cad, 13), (0x3d89, 15), (0x3e04, 15)] {
                        assert_eq!(exports.far_import(4, offset), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                    }
                }
                ("PMGPI", "GPIQUERYDRAWCONTROL") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x3e41));
                    assert_eq!(exports.far_import(4, 0x3ede), Ok(Some((b"PMGRE".as_slice(), 13))));
                }
                ("PMGPI", "GPISETBITMAPBITS" | "GPIQUERYBITMAPBITS") => {
                    let (start, fixup) = if symbol == "GPISETBITMAPBITS" { (0x03bd, 0x0434) } else { (0x0325, 0x039c) };
                    assert_eq!((entry.segment, entry.offset), (3, start));
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), 18))));
                }
                ("PMGPI", "GPIBITBLT" | "GPIWCBITBLT") => {
                    let fixup = if symbol == "GPIBITBLT" { 0x78f3 } else { 0x9b44 };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 19))));
                }
                ("PMGPI", "GPIIMAGE") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x8506));
                    assert_eq!(exports.far_import(4, 0x65e5), Ok(Some((b"PMGRE".as_slice(), 16))));
                }
                ("PMGPI", "GPISETATTRS" | "GPIQUERYATTRS") => {
                    let (fixup, ordinal) = if symbol == "GPISETATTRS" { (0xa442, 17) } else { (0xa308, 16) };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPICREATEREGION" | "GPISETREGION" | "GPIDESTROYREGION" | "GPIEQUALREGION"
                    | "GPIPTINREGION" | "GPIRECTINREGION" | "GPIQUERYREGIONBOX" | "GPIPAINTREGION") => {
                    let (segment, fixup, ordinal) = match symbol {
                        "GPICREATEREGION" => (3, 0x57ca, 15),
                        "GPISETREGION" => (3, 0x5bfc, 16),
                        "GPIDESTROYREGION" => (3, 0x584a, 14),
                        "GPIEQUALREGION" => (3, 0x58cb, 15),
                        "GPIPTINREGION" => (3, 0x59d3, 15),
                        "GPIRECTINREGION" => (3, 0x5b6f, 15),
                        "GPIQUERYREGIONBOX" => (3, 0x5a5b, 15),
                        _ => (4, 0x6921, 14),
                    };
                    assert_eq!(exports.far_import(segment, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPICOMBINEREGION" | "GPIOFFSETREGION" | "GPIQUERYREGIONRECTS" | "GPIQUERYCLIPBOX") => {
                    let (segment, fixup, ordinal) = match symbol {
                        "GPICOMBINEREGION" => (3, 0x5742, 17),
                        "GPIOFFSETREGION" => (3, 0x5952, 15),
                        "GPIQUERYREGIONRECTS" => (3, 0x5aee, 17),
                        _ => (4, 0x9368, 14),
                    };
                    assert_eq!(exports.far_import(segment, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPISETCLIPREGION" | "GPIQUERYCLIPREGION" | "GPIINTERSECTCLIPRECTANGLE"
                    | "GPIEXCLUDECLIPRECTANGLE" | "GPIOFFSETCLIPREGION") => {
                    let (start, fixup, ordinal) = match symbol {
                        "GPISETCLIPREGION" => (0x97ab, 0x6a8c, 15),
                        "GPIQUERYCLIPREGION" => (0x93c5, 0x93df, 13),
                        "GPIINTERSECTCLIPRECTANGLE" => (0x8601, 0x6819, 14),
                        "GPIEXCLUDECLIPRECTANGLE" => (0x8219, 0x6795, 14),
                        _ => (0x88fc, 0x689d, 14),
                    };
                    assert_eq!((entry.segment, entry.offset), (4, start));
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPIQUERYFONTMETRICS" | "GPIQUERYKERNINGPAIRS" | "GPIQUERYWIDTHTABLE") => {
                    let (fixup, ordinal) = match symbol {
                        "GPIQUERYFONTMETRICS" => (0x0601, 15),
                        "GPIQUERYKERNINGPAIRS" => (0x0732, 15),
                        _ => (0x08dd, 16),
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPICREATELOGFONT" | "GPIDELETESETID" | "GPIQUERYNUMBERSETIDS" | "GPIQUERYSETIDS" | "GPIQUERYFONTS") => {
                    let (fixup, ordinal) = match symbol {
                        "GPICREATELOGFONT" => (0x0a72, 16),
                        "GPIDELETESETID" => (0x0b4c, 14),
                        "GPIQUERYNUMBERSETIDS" => (0x07b2, 14),
                        "GPIQUERYSETIDS" => (0x0843, 18),
                        _ => (0x0697, 18),
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPISETCHARSET") => {
                    assert_eq!(exports.far_import(4, 0xa8ac), Ok(Some((b"PMGRE".as_slice(), 17))));
                }
                ("PMGPI", "GPILOADFONTS" | "GPIUNLOADFONTS" | "GPIQUERYFONTFILEDESCRIPTIONS") => {
                    let (fixup, ordinal) = match symbol {
                        "GPILOADFONTS" => (0x1f1c, 13),
                        "GPIUNLOADFONTS" => (0x1f38, 13),
                        _ => (0x1f98, 15),
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))), "{symbol}");
                }
                ("PMGPI", "GPIQUERYCHARSTRINGPOS" | "GPIQUERYCHARSTRINGPOSAT") => {
                    let fixup = if symbol == "GPIQUERYCHARSTRINGPOS" { 0x920a } else { 0x92d8 };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 19))));
                }
                ("PMGPI", "GPICHARSTRING" | "GPICHARSTRINGAT" | "GPICHARSTRINGPOS" | "GPICHARSTRINGPOSAT" | "GPIQUERYTEXTBOX") => {
                    let (fixup, ordinal) = match symbol {
                        "GPICHARSTRING" => (0x7bff, 15),
                        "GPICHARSTRINGAT" => (0x7cba, 15),
                        "GPICHARSTRINGPOS" => (0x7d7a, 20),
                        "GPICHARSTRINGPOSAT" => (0x7ea5, 20),
                        _ => (0x94e4, 17),
                    };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                    let move_fixup = match symbol {
                        "GPICHARSTRINGAT" => Some(0x7c9a),
                        "GPICHARSTRINGPOSAT" => Some(0x7e67),
                        _ => None,
                    };
                    if let Some(fixup) = move_fixup {
                        assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                    }
                }
                ("PMGPI", "GPISETPATTERNSET" | "GPISETPATTERN" | "GPISETPATTERNREFPOINT") => {
                    let fixup = match symbol {
                        "GPISETPATTERNSET" => 0xc868,
                        "GPISETPATTERN" => 0xc99d,
                        _ => 0xcb0b,
                    };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 17))));
                }
                ("PMGPI", "GPIDELETEMETAFILE") => assert_eq!((entry.segment, entry.offset), (3, 0xa2bc)),
                ("PMGPI", "GPISAVEMETAFILE") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0xa5b0));
                    assert_eq!(exports.far_import(3, 0xa5fb), Ok(Some((b"DOSCALLS".as_slice(), 70))));
                }
                ("PMGPI", "GPISETBITMAP") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x0201));
                    assert_eq!(exports.far_import(3, 0x0262), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPIDELETEBITMAP") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x01a1));
                    assert_eq!(exports.far_import(3, 0x01b5), Ok(Some((b"PMGRE".as_slice(), 13))));
                }
                ("PMGPI", "GPISETBITMAPDIMENSION" | "GPIQUERYBITMAPDIMENSION" | "GPIQUERYBITMAPPARAMETERS") => {
                    let fixup = match symbol {
                        "GPISETBITMAPDIMENSION" => 0x01f9,
                        "GPIQUERYBITMAPDIMENSION" => 0x01d7,
                        _ => 0x029d,
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPICREATEBITMAP") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x010e));
                    assert_eq!(exports.far_import(3, 0x0180), Ok(Some((b"PMGRE".as_slice(), 17))));
                }
                ("PMGPI", "GPIRESETBOUNDARYDATA" | "GPIQUERYBOUNDARYDATA") => {
                    let (offset, imports, ordinal) = if symbol == "GPIRESETBOUNDARYDATA" {
                        (0x3498, [0x34bc, 0x34ff], 14)
                    } else {
                        (0x3059, [0x3083, 0x30d2], 15)
                    };
                    assert_eq!((entry.segment, entry.offset), (3, offset));
                    for fixup in imports {
                        assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                    }
                }
                ("PMGPI", "GPIFULLARC" | "GPIPARTIALARC") => {
                    let (fixup, ordinal) = if symbol == "GPIFULLARC" { (0x83a0, 14) } else { (0x8a47, 17) };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPIRESETPS" | "GPIQUERYDEVICE") => {
                    let fixup = if symbol == "GPIRESETPS" { 0x3563 } else { 0x3984 };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPISAVEPS" | "GPIRESTOREPS") => {
                    let (offset, fixup, ordinal) = if symbol == "GPISAVEPS" {
                        (0x964a, 0x6a0d, 13)
                    } else {
                        (0x95cc, 0x69a2, 14)
                    };
                    assert_eq!((entry.segment, entry.offset), (4, offset));
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPIDRAWCHAIN" | "GPIDRAWFROM" | "GPIDRAWSEGMENT" | "GPISETSTOPDRAW"
                    | "GPIQUERYSTOPDRAW" | "GPIREMOVEDYNAMICS" | "GPIDRAWDYNAMICS") => {
                    let offset = match symbol {
                        "GPIDRAWCHAIN" => 0x34b0,
                        "GPIDRAWFROM" => 0x34d2,
                        "GPIDRAWSEGMENT" => 0x34f8,
                        "GPISETSTOPDRAW" => 0x44b2,
                        "GPIQUERYSTOPDRAW" => 0x4528,
                        "GPIREMOVEDYNAMICS" => 0x351e,
                        _ => 0x369a,
                    };
                    assert_eq!((entry.segment, entry.offset), (4, offset));
                }
                ("PMGPI", "GPIGETDATA" | "GPIPUTDATA") => {
                    let location = if symbol == "GPIGETDATA" { (3, 0x7b49) } else { (4, 0x4e48) };
                    assert_eq!((entry.segment, entry.offset), location);
                }
                ("PMGPI", "GPISETELEMENTPOINTER" | "GPIQUERYELEMENTPOINTER" | "GPIOFFSETELEMENTPOINTER"
                    | "GPIDELETEELEMENT" | "GPIDELETEELEMENTRANGE" | "GPILABEL"
                    | "GPISETELEMENTPOINTERATLABEL" | "GPIDELETEELEMENTSBETWEENLABELS") => {
                    let location = match symbol {
                        "GPISETELEMENTPOINTER" => (3, 0x6194),
                        "GPIQUERYELEMENTPOINTER" => (3, 0x623d),
                        "GPIOFFSETELEMENTPOINTER" => (3, 0x6299),
                        "GPIDELETEELEMENT" => (3, 0x63c0),
                        "GPIDELETEELEMENTRANGE" => (3, 0x650b),
                        "GPILABEL" => (4, 0xa07f),
                        "GPISETELEMENTPOINTERATLABEL" => (3, 0x679a),
                        _ => (3, 0x685f),
                    };
                    assert_eq!((entry.segment, entry.offset), location);
                }
                ("PMGPI", "GPIQUERYELEMENTTYPE" | "GPIQUERYELEMENT" | "GPIELEMENT") => {
                    let location = match symbol {
                        "GPIQUERYELEMENTTYPE" => (3, 0x6a3d),
                        "GPIQUERYELEMENT" => (3, 0x6c2c),
                        _ => (4, 0x4ece),
                    };
                    assert_eq!((entry.segment, entry.offset), location);
                }
                ("PMGPI", "GPISETINITIALSEGMENTATTRS" | "GPIQUERYINITIALSEGMENTATTRS"
                    | "GPISETSEGMENTATTRS" | "GPIQUERYSEGMENTATTRS"
                    | "GPISETSEGMENTPRIORITY" | "GPIQUERYSEGMENTPRIORITY") => {
                    let offset = match symbol {
                        "GPISETINITIALSEGMENTATTRS" => 0x7416,
                        "GPIQUERYINITIALSEGMENTATTRS" => 0x74aa,
                        "GPISETSEGMENTATTRS" => 0x7527,
                        "GPIQUERYSEGMENTATTRS" => 0x76f4,
                        "GPISETSEGMENTPRIORITY" => 0x77f7,
                        _ => 0x79f7,
                    };
                    assert_eq!((entry.segment, entry.offset), (3, offset));
                }
                ("PMGPI", "GPISETSEGMENTTRANSFORMMATRIX" | "GPIQUERYSEGMENTTRANSFORMMATRIX" | "GPICALLSEGMENTMATRIX") => {
                    let offset = match symbol {
                        "GPISETSEGMENTTRANSFORMMATRIX" => 0x4e00,
                        "GPIQUERYSEGMENTTRANSFORMMATRIX" => 0x4619,
                        _ => 0x3f8a,
                    };
                    assert_eq!((entry.segment, entry.offset), (3, offset));
                }
                ("PMGPI", "GPISETDRAWINGMODE" | "GPIQUERYDRAWINGMODE" | "GPIOPENSEGMENT"
                    | "GPICLOSESEGMENT" | "GPIDELETESEGMENT" | "GPIDELETESEGMENTS"
                    | "GPIQUERYSEGMENTNAMES" | "GPISETEDITMODE" | "GPIQUERYEDITMODE") => {
                    let (segment, offset) = match symbol {
                        "GPISETDRAWINGMODE" => (3, 0x3659),
                        "GPIQUERYDRAWINGMODE" => (3, 0x30e7),
                        "GPIOPENSEGMENT" => (4, 0xa1a1),
                        "GPICLOSESEGMENT" => (4, 0x9f10),
                        "GPIDELETESEGMENT" => (3, 0x6e60),
                        "GPIDELETESEGMENTS" => (3, 0x7015),
                        "GPIQUERYSEGMENTNAMES" => (3, 0x7377),
                        "GPISETEDITMODE" => (3, 0x60c2),
                        _ => (3, 0x613e),
                    };
                    assert_eq!((entry.segment, entry.offset), (segment, offset));
                }
                ("PMGPI", "GPISETMODELTRANSFORMMATRIX" | "GPIQUERYMODELTRANSFORMMATRIX"
                    | "GPISETPAGEVIEWPORT" | "GPIQUERYPAGEVIEWPORT") => {
                    let (fixup, ordinal) = match symbol {
                        "GPISETMODELTRANSFORMMATRIX" => (0x4c2d, 15),
                        "GPIQUERYMODELTRANSFORMMATRIX" => (0x44c6, 14),
                        "GPISETPAGEVIEWPORT" => (0x4da4, 15),
                        _ => (0x45c0, 14),
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPIQUERYDEFAULTVIEWMATRIX") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x42a6));
                    assert_eq!(exports.far_import(3, 0x4302), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPIBEGINAREA" | "GPIENDAREA") => {
                    let fixup = if symbol == "GPIBEGINAREA" { 0x76d9 } else { 0x80a7 };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPISETCP" | "GPIQUERYCP" | "GPIQUERYDEVICEBITMAPFORMATS") => {
                    let (fixup, ordinal) = match symbol {
                        "GPISETCP" => (0x0bff, 14),
                        "GPIQUERYCP" => (0x0589, 13),
                        _ => (0x030a, 15),
                    };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPIBEGINPATH" | "GPIENDPATH" | "GPIMODIFYPATH" | "GPIFILLPATH" | "GPISTROKEPATH" | "GPISETCLIPPATH") => {
                    let (fixup, ordinal) = match symbol {
                        "GPIBEGINPATH" => (0x7774, 14),
                        "GPIENDPATH" => (0x8135, 14),
                        "GPIMODIFYPATH" => (0x87f5, 15),
                        "GPIFILLPATH" => (0x82cd, 15),
                        "GPISETCLIPPATH" => (0x96f2, 15),
                        _ => (0x99fd, 15),
                    };
                    assert_eq!(exports.far_import(4, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPISETGRAPHICSFIELD" | "GPIQUERYGRAPHICSFIELD"
                    | "GPISETVIEWINGLIMITS" | "GPIQUERYVIEWINGLIMITS") => {
                    let (segment, fixup) = match symbol {
                        "GPISETGRAPHICSFIELD" => (3, 0x5633),
                        "GPIQUERYGRAPHICSFIELD" => (3, 0x43fc),
                        "GPISETVIEWINGLIMITS" => (4, 0x98ed),
                        _ => (3, 0x47e8),
                    };
                    assert_eq!(exports.far_import(segment, fixup), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPICONVERT") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x4209));
                    for fixup in [0x423b, 0x4294] {
                        assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), 17))));
                    }
                }
                ("PMGPI", "GPIQUERYPS" | "GPISETPS") => {
                    let (fixup, ordinal) = if symbol == "GPIQUERYPS" { (0x315e, 14) } else { (0x3335, 16) };
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), ordinal))));
                }
                ("PMGPI", "GPICONVPSH") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x3928));
                }
                ("PMGPI", "DEVESCAPE") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x0f7c));
                    assert_eq!(exports.far_import(3, 0x118e), Ok(Some((b"PMGRE".as_slice(), 18))));
                }
                ("PMGPI", "DEVQUERYCAPS") => {
                    assert_eq!((entry.segment, entry.offset), (3, 0x11e0));
                    assert_eq!(exports.far_import(3, 0x1206), Ok(Some((b"PMGRE".as_slice(), 16))));
                }
                ("PMGPI", "GPIBOX") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x7a05));
                    assert_eq!(exports.far_import(4, 0x7a7b), Ok(Some((b"PMGRE".as_slice(), 14))));
                }
                ("PMGPI", "GPIERASE") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x3f7a));
                    assert_eq!(exports.far_import(4, 0x3fa2), Ok(Some((b"PMGRE".as_slice(), 13))));
                }
                ("PMGPI", "GPIMODIFYPATH") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0x87cc));
                    assert_eq!(exports.far_import(4, 0x87f5), Ok(Some((b"PMGRE".as_slice(), 15))));
                }
                ("PMGPI", "GPIQUERYDEFCHARBOX") => {
                    assert_eq!((entry.segment, entry.offset), (4, 0xd2b4));
                    for (offset, ordinal) in [(0xd316, 16), (0xd381, 17)] {
                        assert_eq!(
                            exports.far_import(4, offset),
                            Ok(Some((b"PMGRE".as_slice(), ordinal)))
                        );
                    }
                }
                ("PMGPI", "GPISETPEL") => assert_eq!((entry.segment, entry.offset), (4, 0x9837)),
                ("PMGPI", "GPILOADPUBLICFONTS" | "GPIUNLOADPUBLICFONTS") => {
                    let (offset, fixup) = if symbol == "GPILOADPUBLICFONTS" {
                        (0x1f40, 0x1f54)
                    } else {
                        (0x1f5c, 0x1f70)
                    };
                    assert_eq!((entry.segment, entry.offset), (3, offset));
                    assert_eq!(exports.far_import(3, fixup), Ok(Some((b"PMGRE".as_slice(), 13))));
                }
                ("PMGRE", "GREINITIALIZE") => {
                    assert_eq!((entry.segment, entry.offset), (1, 0x0438));
                    for (offset, ordinal) in [
                        (0x0458, 251), (0x04d4, 225), (0x04f6, 225),
                        (0x0538, 233), (0x059a, 235), (0x05b0, 235),
                        (0x05bb, 252), (0x05da, 251), (0x05ec, 236), (0x05f4, 252),
                    ] {
                        assert_eq!(exports.far_import(1, offset), Ok(Some((b"PMWIN".as_slice(), ordinal))));
                    }
                    for (offset, ordinal) in [
                        (0x0570, 155), (0x057d, 155), (0x062b, 7),
                        (0x0728, 157), (0x0800, 34), (0x0833, 45),
                    ] {
                        assert_eq!(exports.far_import(1, offset), Ok(Some((b"DOSCALLS".as_slice(), ordinal))));
                    }
                }
                ("PMGRE", "SSFLUSHSEGS") => {
                    assert_eq!((entry.segment, entry.offset), (11, 0x01e8));
                    for (offset, ordinal) in [(0x0213, 161), (0x0238, 39), (0x0266, 162)] {
                        assert_eq!(exports.far_import(11, offset), Ok(Some((b"DOSCALLS".as_slice(), ordinal))));
                    }
                }
                ("PMGRE", "SSSERVER") => {
                    assert_eq!((entry.segment, entry.offset), (11, 0x0277));
                    for (offset, ordinal) in [(0x0281, 143), (0x028a, 141), (0x0297, 142), (0x0561, 37)] {
                        assert_eq!(exports.far_import(11, offset), Ok(Some((b"DOSCALLS".as_slice(), ordinal))));
                    }
                }
                ("PMGRE", "GREENTRY4") => assert_eq!((entry.segment, entry.offset), (1, 0x02c3)),
                _ => (),
            }
            assert_eq!(
                exports.ordinal(symbol.as_bytes()),
                Ok(Some(ordinal)),
                "{symbol}"
            );
        }
        if name == "PMGRE" {
            check_public_font_lifetime(&bytes);
            for (ordinal, segment, offset) in [(105, 7, 2), (106, 1, 0x0010), (107, 1, 0x6b96)] {
                let entry = exports.entry(ordinal).unwrap().unwrap();
                assert_eq!((entry.segment, entry.offset, entry.flags & 1), (segment, offset, 0));
            }
        }
        assert_eq!(exports.ordinal(name.as_bytes()), Ok(None));
        assert_eq!(exports.ordinal(b"UNKNOWN"), Ok(None));
    }
}

fn check_public_font_lifetime(file: &[u8]) {
    let word = |bytes: &[u8], offset: usize| {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap()) as usize
    };
    let ne = u32::from_le_bytes(file[60..64].try_into().unwrap()) as usize;
    let segment = |ordinal: usize| {
        let entry = ne + word(file, ne + 0x22) + (ordinal - 1) * 8;
        let start = word(file, entry) << word(file, ne + 0x32);
        let length = word(file, entry + 2);
        (&file[start..start + length], &file[start + length..])
    };
    let (_, fixups) = segment(14);
    let count = word(fixups, 0);
    let records = &fixups[2..2 + 8 * count];
    // GreEntry3 dispatches public selectors 0x0233 and 0x0234 through this table.
    for (slot, target) in [(0x04a4, 0x49c8), (0x04a8, 0x4c1d)] {
        assert!(records.chunks_exact(8).any(|fixup| {
            fixup[..2] == [3, 0] && word(fixup, 2) == slot
                && word(fixup, 4) == 1 && word(fixup, 6) == target
        }));
    }

    let (font_table, _) = segment(1);
    // Unload decrements the load count and chooses a successful return.
    assert_eq!(&font_table[0x4c9c..0x4ca7], &[0x26, 0xff, 0x4d, 0x0a, 0xe2, 0xee, 0xb8, 1, 0, 0x75, 0x2f]);
    // The final load still skips physical removal while the usage count is nonzero.
    assert_eq!(&font_table[0x4caf..0x4cb4], &[0xe8, 0x3e, 0, 0x75, 0x17]);
    assert_eq!(&font_table[0x4cfa..0x4d00], &[0x26, 0x39, 0x5d, 0x10, 0x75, 0x09]);
    // QF_PUBLIC skips a record whose load count at offset 0x0a is zero.
    assert_eq!(&font_table[0x484a..0x4850], &[0x83, 0x7c, 0xf8, 0, 0x74, 0x77]);
    let (retain, _) = segment(4);
    let (release, _) = segment(6);
    assert_eq!(&retain[0x4405..0x4409], &[0x26, 0xff, 0x47, 0x10]);
    // Releasing the last use considers disposal only if the load count is zero.
    assert_eq!(&release[0x00da..0x00e7], &[0x26, 0xff, 0x4f, 0x10, 0x75, 0x4a, 0x26, 0x83, 0x7f, 0x0a, 0, 0x75, 0x43]);
}

#[test]
fn tables_use_distinct_offset_bases_and_exclude_zero_ordinals() {
    let mut image = [0; 174];
    image[..2].copy_from_slice(b"MZ");
    image[60] = 64;
    let ne = &mut image[64..];
    ne[..2].copy_from_slice(b"NE");
    ne[54] = 1;
    ne[4] = 76;
    ne[6] = 17;
    ne[28] = 2;
    ne[76..93].copy_from_slice(&[
        1, 0, 1, 2, 1, 0x34, 0x12, 1, 255, 3, 0xcd, 0x3f, 1, 0x78, 0x56, 0, 0,
    ]);
    ne[38] = 64;
    ne[40] = 76;
    ne[32] = 6;
    ne[44] = 168;
    ne[64..76].copy_from_slice(b"\x03DLL\0\0\x02AB\x09\0\0");
    image[168..].copy_from_slice(b"\x02CD\x24\x01\0");
    let exports = Exports::open(&image).unwrap();
    assert_eq!(exports.module, b"DLL");
    assert_eq!(exports.entry(0), Ok(None));
    assert_eq!(exports.entry(1), Ok(None));
    assert_eq!(exports.entry(4), Ok(None));
    let fixed = exports.entry(2).unwrap().unwrap();
    assert_eq!((fixed.segment, fixed.offset, fixed.flags), (2, 0x1234, 1));
    let movable = exports.entry(3).unwrap().unwrap();
    assert_eq!(
        (movable.segment, movable.offset, movable.flags),
        (1, 0x5678, 3)
    );
    assert_eq!(exports.named_entry(b"AB"), Ok(None));
    assert_eq!(exports.ordinal(b"DLL"), Ok(None));
    assert_eq!(exports.ordinal(b"AB"), Ok(Some(9)));
    assert_eq!(exports.ordinal(b"CD"), Ok(Some(292)));
    image[64 + 86] = 0;
    assert!(Exports::open(&image).unwrap().entry(3).is_err());
    image[168] = 20;
    assert!(Exports::open(&image).unwrap().ordinal(b"CD").is_err());
    assert!(Exports::open(&image[..173]).is_err());
}

#[test]
#[ignore = "requires original PMGPI.DLL and PMGRE.DLL"]
fn pel_imports_resolve_to_the_exported_gre_entry() {
    let dir = std::path::PathBuf::from(std::env::var_os("GPI_MODULE_DIR").unwrap());
    let bytes = std::fs::read(dir.join("PMGPI.DLL")).unwrap();
    let pm = Exports::open(&bytes).unwrap();
    let bytes = std::fs::read(dir.join("PMGRE.DLL")).unwrap();
    let gre = Exports::open(&bytes).unwrap();
    let ordinal = gre.named_entry(b"GREENTRY4").unwrap().unwrap().ordinal;
    for offset in [0x6b24, 0x9455, 0x949d] {
        assert_eq!(pm.far_import(4, offset), Ok(Some((gre.module, ordinal))));
    }
    assert_eq!(pm.far_import(4, 0x9454), Ok(None));
    assert!(pm.far_import(0, 0).is_err());
}

#[test]
fn far_import_distinguishes_chains_and_additive_fixups() {
    fn put(bytes: &mut [u8], offset: usize, word: u16) {
        bytes[offset..offset + 2].copy_from_slice(&word.to_le_bytes());
    }
    let mut image = [0; 320];
    image[..2].copy_from_slice(b"MZ");
    image[60] = 64;
    let ne = &mut image[64..];
    ne[..2].copy_from_slice(b"NE");
    ne[54] = 1;
    for (offset, value) in [(28, 1), (30, 1), (34, 64), (38, 72), (40, 80), (42, 82)] {
        put(ne, offset, value);
    }
    ne[72..77].copy_from_slice(b"\x01M\0\0\0");
    ne[82..88].copy_from_slice(b"\x05PMGRE");
    for (offset, value) in [(64, 256), (66, 16), (68, 0x100)] {
        put(ne, offset, value);
    }
    put(&mut image, 256, 4);
    put(&mut image, 260, 0xffff);
    put(&mut image, 272, 1);
    image[274..282].copy_from_slice(&[3, 1, 0, 0, 1, 0, 14, 0]);
    assert_eq!(
        Exports::open(&image).unwrap().far_import(1, 4),
        Ok(Some((b"PMGRE".as_slice(), 14)))
    );
    image[275] = 5;
    assert_eq!(Exports::open(&image).unwrap().far_import(1, 4), Ok(None));
    image[275] = 1;
    put(&mut image, 260, 0);
    assert!(Exports::open(&image).unwrap().far_import(1, 8).is_err());
    put(&mut image, 260, 15);
    assert!(Exports::open(&image).unwrap().far_import(1, 8).is_err());
    put(&mut image, 278, 2);
    assert!(Exports::open(&image).unwrap().far_import(1, 0).is_err());
}

#[test]
fn marker_bundle_matches_os2_11_field_offsets() {
    use dcpu32_gpi::marker::MarkerBundle;
    assert_eq!(core::mem::size_of::<MarkerBundle>(), 24);
    assert_eq!(core::mem::offset_of!(MarkerBundle, symbol), 14);
    assert_eq!(core::mem::offset_of!(MarkerBundle, cell), 16);
}
