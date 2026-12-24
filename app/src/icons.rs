//! The program's own icons, drawn on a grid of 20 by 20.
//!
//! Each icon is a list of outlines divided by `|`. An outline starts with its paints: `f` and a
//! color fills it, `s` and a color draws its line, with an optional width.

use kurbo::{Affine, BezPath};
use papermoth_core::raster::{Ink, picture};
use rustc_hash::FxHashMap;

const DOC: &str = "M4.5 2.5h7l4.5 4.5v10.5h-11.5z";
const TEE: &str = "M4.5 3.5h9.5v2.9h-1l-.5-1.5h-2.2v8.2l1.4.5v1H6.8v-1l1.4-.5V4.9H6l-.5 1.5h-1z";

#[rustfmt::skip]
const ICONS: &[(&str, &str)] = &[
    // Files
    ("open", "fy sk M2.5 4.5h5l1.5 2h7.5v10h-14z | f#FBE08A sk M2.6 16.5l2.6-7h13.3l-2.6 7z"),
    ("save", "fb sk M3 3h11.5l2.5 2.5V17H3z | fw M6 3.6h7v4.9H6z | fk M10.4 4.4h1.7v3.2h-1.7z | fw M5.5 10.8h9V17h-9z | sg1 M7 13h6M7 15h6"),
    ("saveas", "fb sk M2.5 3h10.5l2.5 2.5V16h-13z | fw M5.5 3.6h6v4.4h-6z | fw M4.8 10.3h8V16h-8z | fo sk M10.6 14.2l5.6-6.4 2.2 1.9-5.6 6.4-2.8.9z"),
    ("print", "fp sk M6 2.5h8v5H6z | fl sk M2.5 7.5h15v6.8h-15z | fp sk M5.5 11.5h9v6h-9z | sg1 M7.2 13.6h5.6M7.2 15.5h5.6 | fe M14.3 9h1.6v1.4h-1.6z"),
    ("email", "fp sk M2.5 4.8h15v10.7h-15z | sk M2.8 5.2l7.2 6 7.2-6 | sg1 M2.8 15.2l5-5M17.2 15.2l-5-5"),
    ("create", "fp sk {DOC} | sk M11.5 2.5V7H16 | fe sw0.6 M12.3 10.5h2.9v2.4h2.4v2.9h-2.4v2.4h-2.9v-2.4H9.9v-2.9h2.4z"),
    ("combine", "fp sk M2.5 2.5h7v9h-7z | f#DCE9F7 sk M7 7.5h7v9H7z | fb M12.5 3h3.5v3.2h2L15 9.6 12 6.2h1.6V4.6h-1.1z"),
    ("export", "fp sk M2.5 2.5h7l3.5 3.5v11.5H2.5z | sk M9.5 2.5V6H13 | fe s#2C7A3A0.8 M8.5 10.4h4.8V7.7l5 4.3-5 4.3v-2.7H8.5z"),
    ("scan", "fl sk M2.5 11h15v5.5h-15z | fp sk M5 3.5h10V11H5z | sr1.4 M3.5 11h13 | fe M14.4 13.2h1.5v1.4h-1.5z"),
    ("snapshot", "fg sk M2.5 6h3.6l1.3-2h5.2l1.3 2h3.6v10h-15z | fc sk M10 7.6a3.4 3.4 0 1 1 0 6.8a3.4 3.4 0 1 1 0-6.8z"),
    ("info", "fb sk0.8 M10 2.5a7.5 7.5 0 1 1 0 15a7.5 7.5 0 1 1 0-15z | sw2 M10 9.2v4.8 | fw M10 5a1.2 1.2 0 1 1 0 2.4a1.2 1.2 0 1 1 0-2.4z"),
    ("clock", "fp sk1.3 M10 2.5a7.5 7.5 0 1 1 0 15a7.5 7.5 0 1 1 0-15z | sb1.6 M10 5.5V10l3.4 2"),
    ("blank", "fp sk {DOC} | sk M11.5 2.5V7H16"),
    ("pdf", "fp sk {DOC} | sk M11.5 2.5V7H16 | fr M2.5 10.3h11v4.4h-11z | sw1.2 M4.6 12.5h6.800"),
    // Moving about
    ("prev", "fb s#1F4F860.8 M10 2.2a7.8 7.8 0 1 1 0 15.6a7.8 7.8 0 1 1 0-15.6z | fw M10 4.8l5 5.4h-3.1v4.6H8.1v-4.6H5z"),
    ("next", "fb s#1F4F860.8 M10 2.2a7.8 7.8 0 1 1 0 15.6a7.8 7.8 0 1 1 0-15.6z | fw M10 15.2l5-5.4h-3.1V5.2H8.1v4.6H5z"),
    ("first", "fb M4 3.5h12v2.2H4z | fb M10 6.8l6 6.2h-3.7v4H7.7v-4H4z"),
    ("last", "fb M4 14.3h12v2.2H4z | fb M10 13.2l6-6.2h-3.7V3H7.7v4H4z"),
    ("back", "fe s#25692F0.8 M10 2.2a7.8 7.8 0 1 1 0 15.6a7.8 7.8 0 1 1 0-15.6z | fw M4.8 10l5.4-5v3.1h4.6v3.8h-4.6V15z"),
    ("forward", "fe s#25692F0.8 M10 2.2a7.8 7.8 0 1 1 0 15.6a7.8 7.8 0 1 1 0-15.6z | fw M15.2 10l-5.4-5v3.1H5.2v3.8h4.6V15z"),
    // Looking
    ("select", "fw sk1.1 M3 2.6l7.3 8-3.3.3 1.9 4.3-1.8.8-1.9-4.4L3 13.9z | sb1.4 M12.7 4.4h4.6M12.7 15.6h4.6M15 4.4v11.2"),
    ("hand", "fp sk1.1 M6.3 11.3L4.7 9.4c-.9-1-2.3 0-1.6 1.1l3.2 5.3c.7 1.1 1.5 1.7 2.9 1.7h3.2c2 0 3.2-1.2 3.4-3.1l.6-6.1c.1-1.3-1.6-1.5-1.9-.3l-.5 2.2V4.8c0-1.3-1.8-1.3-1.9 0l-.2 4.6-.7-5.8c-.2-1.3-2-1.1-1.9.2l.4 5.6-1.4-4.6c-.4-1.2-2.1-.8-1.8.5z"),
    ("zoom", "f#DCEBFA sk1.4 M8.2 2.8a5.4 5.4 0 1 1 0 10.8a5.4 5.4 0 1 1 0-10.8z | sk2.6 M12.3 12.3l4.6 4.6 | sb1.6 M8.2 5.8v4.8M5.8 8.2h4.8"),
    ("zoomin", "fw sk1.2 M10 2.6a7.4 7.4 0 1 1 0 14.8a7.4 7.4 0 1 1 0-14.8z | sb2 M10 6.3v7.4M6.3 10h7.4"),
    ("zoomout", "fw sk1.2 M10 2.6a7.4 7.4 0 1 1 0 14.8a7.4 7.4 0 1 1 0-14.8z | sb2 M6.3 10h7.4"),
    ("actual", "fp sk {DOC} | sk M11.5 2.5V7H16 | sb1.5 M6.8 10.2l1.4-1v5.2M12 10.2l1.4-1v5.2 | fb M9.9 10.2h1.1v1.1H9.9zM9.9 13h1.1v1.1H9.9z"),
    ("fitpage", "fp sk M4.5 2.5h11v15h-11z | fb M10 4.2l2.4 2.6H7.6zM10 15.8l2.4-2.6H7.6zM5.8 10l2.4-2.3v4.6zM14.2 10l-2.4-2.3v4.6z | fb M9.4 9.4h1.2v1.2H9.4z"),
    ("fitwidth", "fp sk M3 4h14v13.5M3 17.5V4 | fb M4 10.5l3.4-3v2h5.2v-2l3.4 3-3.4 3v-2H7.4v2z"),
    ("fitvis", "fp sk M3 3h14v14H3z | sb1 M5.5 5.5h9v9h-9z | sg1 M7 8h6M7 10h6M7 12h4"),
    ("single", "fp sk M5 2.5h10v15H5z | sg1 M7 6h6M7 8.5h6M7 11h6M7 13.5h4"),
    ("cont", "fp sk M5 1.5h10v7H5zM5 11h10v7.5H5z | sg1 M7 4h6M7 6.2h6M7 13.5h6M7 15.8h6"),
    ("two", "fp sk M1.8 4h7.7v12H1.8zM10.5 4h7.7v12h-7.7z | sg1 M3.5 7h4.3M3.5 9.5h4.3M3.5 12h4.3M12.2 7h4.3M12.2 9.5h4.3M12.2 12h4.3"),
    ("beside", "fp sk M1.8 3h7.200v14H1.800z | f#E6EEF8 sk M11 3h7.200v14H11z | sg1 M3.500 6h3.800M3.500 8.500h3.800M3.500 11h3.800M12.700 6h3.800M12.700 8.500h3.800M12.700 11h3.800"),
    ("twocont", "fp sk M2 1.5h7.3v7.2H2zM10.7 1.5H18v7.2h-7.3zM2 11h7.3v7.5H2zM10.7 11H18v7.5h-7.3z | sg1 M3.8 4h3.7M3.8 6.2h3.7M12.5 4h3.7M12.5 6.2h3.7M3.8 13.5h3.7M12.5 13.5h3.7"),
    ("rotl", "sb1.9 M5 7.5A6.3 6.3 0 1 1 3.8 11.6 | fb M2.6 2.9l.8 6.3 5.7-2.7z"),
    ("rotr", "sb1.9 M15 7.5A6.3 6.3 0 1 0 16.2 11.6 | fb M17.4 2.9l-.8 6.3-5.7-2.7z"),
    ("full", "fc sk M2.5 3.5h15v10.5h-15z | sk1.6 M7 17h6M10 14.2V17 | fw M4.4 5.3h3.4L4.4 8.7zM15.6 12.2h-3.4l3.4-3.4z"),
    ("read", "fp sk M10 5C7.8 3.4 5 3.2 2.5 3.8v11.7c2.5-.6 5.3-.4 7.5 1.2 2.2-1.6 5-1.8 7.5-1.2V3.8C15 3.2 12.2 3.4 10 5z | sk1 M10 5v11.7 | sg1 M4.3 7c1.4-.2 2.7 0 3.9.5M4.3 9.6c1.4-.2 2.7 0 3.9.5M15.7 7c-1.4-.2-2.7 0-3.9.5M15.7 9.6c-1.4-.2-2.7 0-3.9.5"),
    ("night", "fv s#4C35780.8 M12.6 2.8a7.6 7.6 0 1 0 4.8 10.6A6.3 6.3 0 0 1 12.6 2.8z"),
    ("find", "fg sk M4.4 3.5h3.3v4.8h4.6V3.5h3.3l2.2 8.6v4.4h-6v-4.6H8.2v4.6h-6v-4.4z | fc sk0.8 M3.6 12.2h3.3v3H3.6zM13.1 12.2h3.3v3h-3.3z"),
    ("search", "f#DCEBFA sk1.4 M8.2 2.8a5.4 5.4 0 1 1 0 10.8a5.4 5.4 0 1 1 0-10.8z | sk2.6 M12.3 12.3l4.6 4.6"),
    ("eye", "fw sk1.2 M1.8 10C4.2 6.2 7 4.5 10 4.5s5.8 1.7 8.2 5.5c-2.4 3.8-5.2 5.5-8.2 5.5S4.2 13.8 1.8 10z | fb M10 7a3 3 0 1 1 0 6a3 3 0 1 1 0-6z | fk M10 8.7a1.3 1.3 0 1 1 0 2.6a1.3 1.3 0 1 1 0-2.6z"),
    ("eyeoff", "sg1.2 M1.8 10C4.2 6.2 7 4.5 10 4.5s5.8 1.7 8.2 5.5c-2.4 3.8-5.2 5.5-8.2 5.5S4.2 13.8 1.8 10z | sg1.4 M4 16L16 4"),
    // Comments
    ("note", "fy sk M2.5 3h15v10.2h-7L6.8 17v-3.8H2.5z | sk1 M5 6h10M5 8.3h10M5 10.6h6"),
    ("highlight", "f#FFE45C M2 13.4h12.5v4H2z | fo sk M8.6 11.6l6.2-8.4 2.7 2-6.2 8.4z | fk M8.6 11.6l2.7 2-3.3 1.1z"),
    ("underline", "fk {TEE} | se1.9 M3 17.2h13"),
    ("strike", "fk {TEE} | sr1.8 M2.5 9.6h14.5"),
    ("squiggly", "fk {TEE} | se1.5 M2.5 17c1.2-1.7 2.2-1.7 3.4 0s2.2 1.7 3.4 0 2.2-1.7 3.4 0 2.2 1.7 3.4 0"),
    ("insert", "fk M3 3.5h8v2.5h-.9l-.4-1.3H8v7l1.2.4v.9H4.8v-.9l1.2-.4v-7H4.3L3.9 6H3z | fb M13.3 9.5l4 7.5h-8z"),
    ("replace", "fk M3 3.5h8v2.5h-.9l-.4-1.3H8v7l1.2.4v.9H4.8v-.9l1.2-.4v-7H4.3L3.9 6H3z | sr1.6 M1.5 8.4h11 | fb M14 10.5l3.6 6.5h-7.2z"),
    ("textbox", "fw sk1.2 M2 4h16v12H2z | fk M6 6.5h8v2.2h-.8l-.4-1.1h-1.9v5.1l1.2.4v.7H7.9v-.7l1.2-.4V7.6H7.2l-.4 1.1H6z"),
    ("typewriter", "fk {TEE} | sb1.4 M15.8 3.5v11.2M14.3 3.5h3M14.3 14.7h3 | sg1.2 M3.5 17.5h13"),
    ("callout", "fw sk1.2 M8 3h10v7.5H8z | sk1 M10 5.5h6M10 7.8h6 | sr1.4 M8 7.5L5.5 9.5 3.5 15.5 | fr M2.5 17.5l-.4-4.2 3.2 1.1z"),
    ("line", "sr1.9 M3 17L17 3"),
    ("arrow", "sr1.9 M3 17l11-11 | fr M17.5 2.5l-1.8 6.7-4.9-4.9z"),
    ("rect", "f#FBE3E1 sr1.7 M2.8 4.5h14.4v11H2.8z"),
    ("oval", "f#FBE3E1 sr1.7 M10 4a7.4 6 0 1 1 0 12a7.4 6 0 1 1 0-12z"),
    ("polygon", "f#FBE3E1 sr1.7 M6 3.5h8.5l3 7-6.5 6.5-8.5-4z"),
    ("cloud", "f#FBE3E1 sr1.5 M5 7.5c-.4-2.6 3-4 4.5-2 1.6-2.2 5.4-1.2 5.2 1.6 2.8-.2 3.9 3.4 1.5 4.7 1.2 2.6-1.8 4.8-4 3.2-1.4 2.2-4.8 2-5.6-.4-2.7 1-5-1.7-3.5-3.9C.8 9.4 2 6.6 5 7.5z"),
    ("polyline", "sr1.7 M2.5 15.5l4-9 5 6.5 3-9.5 3 4"),
    ("pencil", "fy sk M4 12.5L13 3.2l3.6 3.4L7.5 16z | f#F3D9B8 sk M4 12.5L7.5 16l-4.8 1.3z | fk M2.7 17.3l.5-1.9 1.4 1.4z | fr sk M13 3.2l1.3-1.3 3.6 3.4-1.3 1.3z"),
    ("eraser", "f#F2A7A0 sk M3 12.6l7.6-8 6.2 5.8-6.4 6.8H7.3z | fw sk M3 12.6l3.4-3.6 6.2 5.9-2.2 2.3H7.3z | sg1.2 M9 17.4h8.5"),
    ("stamp", "f#D9A066 sk M8 3.2c0-2 4-2 4 0 0 1.6-.8 2.6-.8 5h4.3v3.6h-11V8.200h4.3c0-2.400-.8-3.400-.8-5z | fr sk M3 13h14v2.200H3z | sr1.3 M3.500 17.600h13"),
    ("clip", "sk1.5 M14.6 9.2l-5.500 5.700c-2.700 2.700-6.400-.9-3.800-3.600l6.300-6.500c1.800-1.800 4.300.6 2.500 2.500l-5.900 6.100c-.9.9-2.100-.3-1.200-1.200l5-5.200"),
    ("link", "sb1.9 M8.500 11.500l3-3M9.300 6.300l1.500-1.500c2.800-2.800 7.200 1.500 4.400 4.400l-1.500 1.500M10.700 13.700l-1.500 1.500C6.400 18 2 13.700 4.800 10.800l1.500-1.500"),
    ("ruler", "f#F7DE9B sk M1.800 13.600L13.600 1.800l4.600 4.600L6.400 18.200z | sk1 M5 10.600l1.700 1.700M7.200 8.400l2.500 2.500M9.400 6.200l1.700 1.700M11.600 4l2.500 2.500"),
    ("perimeter", "sb1.6 M4 15.500l1.500-10 7-2 4 8.500 | fw sb1.1 M2.700 14.200h2.600v2.600H2.700zM4.200 4.200h2.600v2.600H4.200zM11.200 2.200h2.600v2.600h-2.600zM15.200 10.700h2.600v2.600h-2.600z"),
    ("area", "f#CFE3F8 sb1.5 M4 15.500l1.500-10 7-2 4 8.500z | fw sb1.1 M2.700 14.200h2.600v2.600H2.700zM4.200 4.200h2.600v2.600H4.200zM11.200 2.200h2.600v2.600h-2.600zM15.200 10.700h2.600v2.600h-2.600z"),
    ("tick", "se2.8 M3.500 10.500l4.200 4.700L16.500 4.500"),
    ("cross", "sr2.8 M4.500 4.500l11 11M15.500 4.500l-11 11"),
    ("dot", "fk M10 5.500a4.500 4.500 0 1 1 0 9a4.500 4.500 0 1 1 0-9z"),
    ("reply", "fb M8 3.500v3.300c6 .2 8.800 3.700 9.500 9.200-2-3-4.700-4.300-9.500-4.300V15L2 9.200z"),
    ("filter", "fc sk M2.500 3.500h15l-5.800 6.700v6.300l-3.400-2v-4.300z"),
    ("sort", "sk1.500 M4 5h6M4 9h5M4 13h4 | sb1.800 M14.500 4v11 | fb M14.500 17.500l-3-4h6z"),
    // Changing pages
    ("edittext", "fp sk {DOC} | sg1 M6.500 9.500h4M6.500 12h4M6.500 14.500h4 | sb1.600 M13 7.500h4.500M13 17h4.500M15.200 7.500V17"),
    ("editobject", "sb1 M2.500 2.500h11v11h-11z | fw sb1 M1.500 1.500h2.200v2.200H1.500zM12.400 1.500h2.200v2.200h-2.200zM1.500 12.400h2.200v2.200H1.500z | fw sk1.1 M8.500 7.200l8.300 6.500-3.900.6 1.700 3.500-1.600.8-1.700-3.500-2.700 2.800z"),
    ("addtext", "fk {TEE} | fe sw0.500 M13.700 10.500h2.500v2.300h2.300v2.500h-2.300v2.300h-2.500v-2.300h-2.300v-2.500h2.300z"),
    ("image", "f#CFE6FA sk M2.500 4h15v12.500h-15z | fy M6.500 6a1.700 1.700 0 1 1 0 3.400a1.700 1.700 0 1 1 0-3.400z | fe M3 16l4.500-5 2.700 2.900 3.500-4.700 3.500 5V16z"),
    ("crop", "sk1.900 M5.500 1.500v13h13M1.500 5.500h13v13 | sb1 M7.500 12.500l5-5"),
    ("redact", "fp sk {DOC} | fk M6.300 8.400h7.900v2.300H6.300zM6.300 12.200h5v2.300h-5z | sg1 M12.500 13.300h1.800"),
    ("insertpages", "fp sk M2.500 2.500h8v11h-8z | fp sk M9.500 6.500h8v11h-8z | se2 M13.500 9.500v5M11 12h5"),
    ("deletepages", "fp sk M2.500 2.500h8v11h-8z | fp sk M9.500 6.500h8v11h-8z | sr1.900 M11.500 10l4 4M15.500 10l-4 4"),
    ("extract", "fp sk M2.500 6.500h9v11h-9z | fb M8 10.500c0-4 2-5.500 5-5.500V2.500L18 6.500l-5 4V8c-2.500 0-3.500.7-5 2.500z"),
    ("replacepages", "fp sk M2.500 2.500h8v10h-8zM9.500 7.500h8v10h-8z | sb1.500 M13 3h2.500v2.500M7 17H4.500v-2.500"),
    ("split", "fp sk M3 2.500h14v5.500H3zM3 12h14v5.500H3z | sr1.300 M2 10h2.500M6.700 10h2.500M11.400 10h2.500M16 10h2"),
    ("duplicate", "fp sk M2.500 2.500h9v11h-9z | f#E6F0FB sk M8 6.500h9v11H8z"),
    ("number", "fp sk {DOC} | sb1.400 M8.300 9.200l-1 6M11.800 9.200l-1 6M6.500 11h6.500M6 13.400h6.500"),
    ("watermark", "fp sk {DOC} | s#9CB8D83 M6.500 15L14 7.500"),
    ("header", "fp sk M4 2.500h12v15H4z | fb M5.500 4h9v2h-9zM5.500 14h9v2h-9z | sg1 M6 8.500h8M6 11h8"),
    ("background", "f#F8E6B8 sk {DOC} | sk1 M11.500 2.500V7H16"),
    ("ocr", "sb1.700 M2.500 6V2.500H6M14 2.500h3.500V6M17.500 14v3.500H14M6 17.500H2.500V14 | fk M8.700 5h2.600l3.300 9.500h-2.300l-.6-2H8.200l-.6 2H5.400zM8.800 10.700h2.400L10 7z"),
    ("compare", "fp sk M2 3h7.200v14H2zM10.800 3H18v14h-7.200z | sg1 M3.700 6h3.800M3.700 13h3.800M12.500 6h3.800M12.500 13h3.800 | sr1.700 M3.700 9.500h3.800 | se1.700 M12.500 9.500h3.800"),
    ("shrink", "fp sk M6.500 6h7v8h-7z | fb M10 5.200L7.500 2.200h5zM10 14.800l-2.500 3h5zM5.500 10L2.300 7.500v5zM14.500 10l3.200-2.500v5z"),
    ("flatten", "f#DCE9F7 sk M10 2.500l7.500 3.300L10 9.100 2.500 5.800z | sb1.700 M10 9.500v4 | fb M10 15.500l-2.700-3h5.400z | sk1.700 M3 17.500h14"),
    ("versions", "fp sk M5.500 2.500h7l3.500 3.500v8h-10.500z | sg1 M7.500 7.500h6M7.500 10h6 | fw sk1.200 M6 9.500a4 4 0 1 1 0 8a4 4 0 1 1 0-8z | sb1.200 M6 11.500v2l1.500 1"),
    // Safety and signing
    ("lock", "sk1.700 M6.500 9V6.300a3.500 3.500 0 0 1 7 0V9 | fy sk M4 9h12v8.500H4z | fk M9.200 11.500h1.600v3.500H9.200z"),
    ("unlock", "sk1.700 M6.500 9V6.300a3.500 3.500 0 0 1 6.700-1.300 | fy sk M4 9h12v8.500H4z | fk M9.200 11.500h1.600v3.500H9.200z"),
    ("sign", "sb1.500 M2.200 15.500c1.800-4.500 3.300-5 3.100-2-.1 2.500 1.300 2 2.600-.4.500 1.800 1.500 2 3.200.6 | fk M11 11.800l5.200-8 2.200 1.500-5.200 7.900-2.600 1.400z | sg1.200 M2.500 17.800h15"),
    ("initials", "sb1.700 M3 14.500L4.500 4.500l2.500 7 2.500-7 1.500 10M13 14.500c3.500 1 5-1.500 2.500-3.200-3-2-2-6.800 2-6.300 | sg1.200 M2.500 17.800h15"),
    ("certificate", "fp sk M2.500 3.500h15v10h-15z | sg1 M5 6.500h7M5 9h5 | fr sk0.900 M14 9a2.800 2.800 0 1 1 0 5.600a2.800 2.800 0 1 1 0-5.600z | fr M12.500 14.200l-.8 4.300 2.300-1.300 2.300 1.300-.8-4.300z"),
    ("verify", "fp sk {DOC} | sk M11.500 2.500V7H16 | se2.200 M6.800 11.800l2.400 2.700 4.300-5"),
    ("warn", "fy sk M10 2.500l8.300 14.500H1.700z | sk1.900 M10 7.500v4.500 | fk M10 13.400a1.100 1.100 0 1 1 0 2.200a1.100 1.100 0 1 1 0-2.200z"),
    // Forms
    ("forms", "fp sk {DOC} | sk M11.500 2.500V7H16 | fw sb1.200 M6.500 9h7v2.200h-7zM6.500 13h7v2.200h-7z"),
    ("textfield", "fw sb1.300 M2 5.500h16v9H2z | sk1.300 M4.500 7.500h2.500M4.500 12.500h2.500M5.750 7.500v5 | sg1 M9 10h6"),
    ("checkbox", "fw sb1.300 M3.500 3.500h13v13h-13z | sk2.200 M6.500 10l2.500 3 4.700-6"),
    ("radio", "fw sb1.300 M10 3a7 7 0 1 1 0 14a7 7 0 1 1 0-14z | fk M10 6.800a3.200 3.200 0 1 1 0 6.400a3.200 3.200 0 1 1 0-6.400z"),
    ("combo", "fw sb1.300 M2 5.500h16v9H2z | fc sb1.100 M12.500 5.500H18v9h-5.500z | fk M13.700 8.800h3.100l-1.550 2.400z | sg1 M4 10h6"),
    ("listbox", "fw sb1.300 M3 3h14v14H3z | fc M4 7h12v3H4z | sk1 M5.500 5.200h8M5.500 8.500h8M5.500 11.700h8M5.500 14.500h8"),
    ("button", "fl sk1.200 M2 6h16v8.500H2z | sk1.200 M6 10.200h8"),
    ("sigfield", "fw sb1.300 M2 5h16v10H2z | sk1.300 M4 12c1-3.500 2.300-4 2.300-1.500 0 1.700 1 1.500 2-.2.500 1.400 1.300 1.400 2.300.5 | sr1.500 M12.500 8.500l3 3M15.500 8.500l-3 3"),
    // Panels
    ("pages", "fp sk M3 2.500h8.500v11H3z | f#E6F0FB sk M8.500 6.500H17v11H8.500z | sg1 M10.300 9.500h5M10.300 12h5M10.300 14.500h3"),
    ("bookmark", "fb s#1F4F861 M5 2.500h10v15l-5-4.200-5 4.200z"),
    ("layers", "fc sk M10 9.500l7.500 3.300-7.500 3.500-7.500-3.500z | f#F6E7B8 sk M10 6l7.500 3.300L10 12.800 2.500 9.300z | fp sk M10 2.500l7.500 3.300L10 9.300 2.500 5.800z"),
    ("history", "fw sk1.200 M10.500 3a7 7 0 1 1 0 14a7 7 0 0 1-6.700-5 | fk M1.500 9.800l5.300-.3-2.900 4.300z | sb1.600 M10.500 6v4.300l3 1.800"),
    // Everyday things
    ("undo", "fb M7.500 3v3.200c5.500 0 9.500 2.800 9.500 8.800-1.500-3.500-4.500-4.700-9.500-4.700v3.400L2 8.400z"),
    ("redo", "fb M12.500 3v3.200C7 6.200 3 9 3 15c1.500-3.500 4.500-4.700 9.500-4.700v3.400L18 8.400z"),
    ("copy", "fp sk M3 2.500h7.500V13H3z | fp sk M8 7h9v10.500H8z | sg1 M10 10h5M10 12.300h5M10 14.600h3"),
    ("cut", "sg1.600 M6 2.500l6 9.500M14 2.500L8 12 | fw sr1.500 M6.500 12.200a2.500 2.500 0 1 1 0 5a2.500 2.500 0 1 1 0-5zM13.500 12.200a2.500 2.500 0 1 1 0 5a2.500 2.500 0 1 1 0-5z"),
    ("paste", "ft sk M3.500 3.500h13v14h-13z | fl sk M7 2h6v3H7z | fp sk0.900 M6 7h8v8.500H6z | sg1 M7.500 9.500h5M7.500 12h5"),
    ("trash", "fl sk M4.500 6h11l-1 11.500h-9z | sk1.600 M3 5.500h14M8 5.300V3h4v2.300 | sg1.200 M8 8.500l.4 6.500M12 8.500l-.4 6.500"),
    ("gear", "fg sk0.900 M8.700 2h2.600l.4 2.100 1.500.7 1.900-1.200 1.800 1.900-1.200 1.800.6 1.500 2.200.5v2.600l-2.200.4-.6 1.500 1.200 1.900-1.800 1.800-1.900-1.200-1.500.6-.4 2.100H8.700l-.4-2.100-1.500-.6-1.900 1.200-1.800-1.800 1.200-1.900-.6-1.500L1.500 11.900V9.300l2.200-.5.6-1.500L3.100 5.500l1.800-1.900 1.900 1.200 1.500-.7zM10 7.700a2.900 2.900 0 1 0 0 5.800a2.900 2.900 0 1 0 0-5.800z"),
    ("plus", "sb2.200 M10 4v12M4 10h12"),
    ("minus", "sb2.200 M4 10h12"),
    ("up", "fk M10 6l5.500 7h-11z"),
    ("down", "fk M10 14l5.500-7h-11z"),
    ("left", "fk M6 10l7-5.500v11z"),
    ("right", "fk M14 10L7 4.500v11z"),
    ("x", "sk1.800 M5 5l10 10M15 5L5 15"),
    ("ok", "sk2.200 M4 10.500l4 4.300L16 5.500"),
    ("star", "fy sk0.900 M10 2.200l2.400 5 5.400.7-4 3.800 1 5.500-4.800-2.700-4.800 2.700 1-5.500-4-3.800 5.400-.7z"),
    ("word", "fp sk {DOC} | sk M11.500 2.500V7H16 | sb1.500 M6.500 9.500h7.500M6.500 12h7.500M6.500 14.500h5"),
    ("excel", "fp sk {DOC} | sk M11.500 2.500V7H16 | f#D9F0DD se1.200 M6.300 9h7.900v6.500H6.300zM6.300 12.200h7.900M10.200 9v6.500"),
    ("text", "fp sk {DOC} | sk M11.500 2.500V7H16 | sk1.200 M6.500 9.500h7.500M6.500 12h7.500M6.500 14.500h5"),
    ("web", "fc sk1.200 M10 2.500a7.500 7.500 0 1 1 0 15a7.500 7.500 0 1 1 0-15z | sk1 M2.500 10h15M10 2.500c-4.500 4-4.500 11 0 15M10 2.500c4.500 4 4.500 11 0 15"),
    ("speaker", "fg sk M2.500 7.500h3.500L10.500 3.500v13L6 12.500H2.500z | sb1.600 M12.800 7.300c1.500 1.500 1.500 3.900 0 5.400M15 5c2.800 2.800 2.800 7.200 0 10"),
    ("help", "fb sk0.800 M10 2.500a7.500 7.500 0 1 1 0 15a7.500 7.500 0 1 1 0-15z | sw1.800 M7.800 8c0-3 4.600-3 4.600-.2 0 1.900-2.400 1.900-2.400 4 | fw M10 13.200a1.100 1.100 0 1 1 0 2.200a1.100 1.100 0 1 1 0-2.200z"),
    ("grid", "fw sk1 M3 3h14v14H3z | sc1 M6.500 3v14M10 3v14M13.500 3v14M3 6.500h14M3 10h14M3 13.500h14"),
    ("batch", "fp sk M2.500 2.500h7v9h-7zM5 5h7v9H5z | f#E6F0FB sk M7.500 7.500h7v9h-7z | fo M15.500 9l3 3-3 3z"),
    ("spell", "fk M3.500 9L6 2.500h1.500L10 9H8.500L8 7.500H5.500L5 9zM5.900 6.300h1.700l-.85-2.400z | fk M11 2.500h2.700c2.300 0 2.500 2.600.8 3 2 .4 1.800 3.500-.9 3.500H11zM12.400 3.700v1.300h1.200c.9 0 .9-1.300 0-1.300zM12.400 6.200v1.600h1.200c1.100 0 1.100-1.600 0-1.600z | se2.200 M5 14l3 3 6.500-6"),
    ("fliph", "sg1 M10 2.500v2.500M10 7v2.500M10 11.500v2.500M10 16v1.500 | fb M8.300 4.500v11L2.200 15.500z | fc sb1 M11.700 4.500v11L17.800 15.500z"),
    ("flipv", "sg1 M2.500 10h2.500M7 10h2.500M11.500 10h2.500M16 10h1.500 | fb M4.500 8.300h11L15.500 2.200z | fc sb1 M4.500 11.700h11L15.500 17.800z"),
    ("front", "fl sk1 M9 9h8.500v8.500H9z | fb sk1 M2.500 2.500h10v10h-10z"),
    ("behind", "fb sk1 M2.500 2.500h10v10h-10z | fw sk1 M7.500 7.500h10v10h-10z"),
    ("alignl", "sk1.300 M3 4.500h14M3 8.200h9M3 11.900h14M3 15.600h7"),
    ("alignc", "sk1.300 M3 4.500h14M5.500 8.200h9M3 11.900h14M6.500 15.600h7"),
    ("alignr", "sk1.300 M3 4.500h14M8 8.200h9M3 11.900h14M10 15.600h7"),
    ("alignj", "sk1.300 M3 4.500h14M3 8.200h14M3 11.900h14M3 15.600h14"),
    ("logo", "f#B3261E M3 2h9.200l4.800 4.800v11.200H3z | f#E9857E M12.200 2v4.800H17z | \
        f#FFF4E6 M10 10.800C8.600 8.500 6 7.900 4.200 8.500C4.100 11.300 6 13.300 9.200 13.200L10 12.500L10.800 13.200C14 13.300 15.900 11.300 15.800 8.500C14 7.900 11.400 8.500 10 10.800z | \
        f#F6CFC6 M9.300 13.500C7.300 13.500 6.100 14.500 6.500 16.500C8.200 17 9.600 16 9.900 14.200zM10.700 13.500C12.700 13.500 13.900 14.500 13.500 16.500C11.800 17 10.400 16 10.100 14.200z | \
        f#5E1410 M10 9.700C10.700 9.700 10.900 10.600 10.850 11.600L10.500 15C10.400 15.700 9.600 15.700 9.500 15L9.150 11.600C9.100 10.600 9.300 9.700 10 9.700z | \
        f#B3261E M7 9.900a0.900 0.900 0 1 0 0.010 0zM13 9.900a0.900 0.900 0 1 0 0.010 0z | \
        s#FFF4E60.550 M9.700 9.800C9.500 8.500 8.900 7.600 7.900 7.100M10.300 9.800C10.500 8.500 11.100 7.600 12.100 7.100"),
];

fn color(s: &str, dark: bool) -> [u8; 4] {
    if let Some(h) = s.strip_prefix('#') {
        let v = u32::from_str_radix(h, 16).unwrap_or(0);
        return [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255];
    }
    let v: u32 = match (s, dark) {
        ("k", false) => 0x3B424B,
        ("k", true) => 0xC9D0D8,
        ("w", false) => 0xFFFFFF,
        ("w", true) => 0x2B3036,
        ("p", false) => 0xFDFDFC,
        ("p", true) => 0x3A4149,
        ("g", false) => 0x8B949E,
        ("g", true) => 0x929BA6,
        ("l", false) => 0xD7DCE2,
        ("l", true) => 0x59626C,
        ("b", false) => 0x2C6DB4,
        ("b", true) => 0x5B9BE0,
        ("c", false) => 0x9CC4EC,
        ("c", true) => 0x3F6E9E,
        ("r", _) => 0xCB362E,
        ("o", _) => 0xE98A2E,
        ("y", _) => 0xF5C842,
        ("e", _) => 0x3A9A4A,
        ("t", _) => 0xBE8F58,
        ("v", _) => 0x7B5BB8,
        _ => 0xFF00FF,
    };
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
}

fn read(spec: &str, dark: bool) -> Vec<Ink> {
    spec.replace("{DOC}", DOC)
        .replace("{TEE}", TEE)
        .split('|')
        .map(|part| {
            let part = part.trim();
            let at = part.find('M').unwrap_or(0);
            // A color written as #RRGGBB cannot hold an M, so the first one starts the outline.
            let mut ink = Ink { path: BezPath::from_svg(&part[at..]).unwrap_or_default(), ..Default::default() };
            for w in part[..at].split_whitespace() {
                let rest = &w[1..];
                let n = if rest.starts_with('#') { 7.min(rest.len()) } else { 1.min(rest.len()) };
                let c = color(&rest[..n], dark);
                match &w[..1] {
                    "f" => ink.fill = Some(c),
                    _ => ink.line = Some((c, rest[n..].parse().unwrap_or(1.1))),
                }
            }
            ink
        })
        .collect()
}

/// Those whose colors say something.
const KEEP: &[&str] = &["logo", "warn", "pdf", "ok"];

fn draw(name: &str, spec: &str, n: u32, dark: bool, one: bool) -> Vec<u8> {
    let (size, m) = (n as u16, Affine::scale(n as f64 / 20.));
    if !one || KEEP.contains(&name) {
        return picture(size, size, m, &read(spec, dark)).rgba;
    }
    // Lines only. What lies in front still covers what is behind it.
    const WHITE: [u8; 4] = [255; 4];
    let mut a = vec![0u32; (n * n) as usize];
    let mut lay = |ink: Ink, add: bool| {
        let t = picture(size, size, m, &[ink]).rgba;
        for (a, t) in a.iter_mut().zip(t.chunks_exact(4)) {
            let t = t[3] as u32;
            *a = if add { t + *a * (255 - t) / 255 } else { *a * (255 - t) / 255 };
        }
    };
    for i in read(spec, false) {
        let b = kurbo::Shape::bounding_box(&i.path);
        let pale = i.fill.is_some_and(|c| c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32 > 1700);
        let dot = b.width().max(b.height()) < 3.4;
        let shape = |fill, line| Ink { path: i.path.clone(), fill, line };
        match i.line {
            None if !pale || dot => lay(shape(Some(WHITE), None), true),
            line => {
                if i.fill.is_some() {
                    lay(shape(Some(WHITE), None), false);
                }
                lay(shape(None, Some((WHITE, line.map_or(1.1, |l| l.1).max(1.1)))), true);
            }
        }
    }
    a.into_iter().flat_map(|a| [a as u8; 4]).collect()
}

/// The names of all icons.
pub static NAMES: std::sync::LazyLock<Vec<&'static str>> = std::sync::LazyLock::new(|| ICONS.iter().map(|i| i.0).collect());

/// All icons, drawn into one texture at the size of the screen's pixels.
#[derive(Default)]
pub struct Icons {
    sheet: Option<egui::TextureHandle>,
    at: FxHashMap<&'static str, usize>,
    made: (u32, bool, bool),
    ink: egui::Color32,
    /// Those shown in another size than on a toolbar, by name and dots.
    other: std::cell::RefCell<FxHashMap<(&'static str, u32), egui::TextureHandle>>,
}

const COLS: usize = 16;

impl Icons {
    /// Draw them anew when the screen or the theme changes.
    /// With an ink, all but a few have only that color.
    pub fn prepare(&mut self, ctx: &egui::Context, dark: bool, ink: Option<egui::Color32>) {
        self.ink = ink.unwrap_or(egui::Color32::WHITE);
        let one = ink.is_some();
        let ppp = ctx.pixels_per_point();
        let cell = (20. * ppp).round().max(16.) as u32;
        if self.made == (cell, dark, one) {
            return;
        }
        self.made = (cell, dark, one);
        self.other.borrow_mut().clear();
        let c = cell as usize;
        let rows = ICONS.len().div_ceil(COLS);
        let (w, h) = (c * COLS, c * rows);
        let mut rgba = vec![0u8; w * h * 4];
        for (i, (name, spec)) in ICONS.iter().enumerate() {
            let t = draw(name, spec, cell, dark, one);
            let (x, y) = (i % COLS * c, i / COLS * c);
            for r in 0..c {
                let d = ((y + r) * w + x) * 4;
                rgba[d..d + c * 4].copy_from_slice(&t[r * c * 4..(r + 1) * c * 4]);
            }
            self.at.insert(name, i);
        }
        let img = egui::ColorImage::from_rgba_premultiplied([w, h], &rgba);
        self.sheet = Some(ctx.load_texture("icons", img, egui::TextureOptions::LINEAR));
    }

    pub fn has(&self, name: &str) -> bool {
        self.at.contains_key(name)
    }

    pub fn paint(&self, p: &egui::Painter, name: &str, r: egui::Rect, alpha: f32) {
        self.paint_in(p, name, r, self.ink.gamma_multiply(alpha));
    }
    /// In another color, if icons have only one.
    pub fn paint_in(&self, p: &egui::Painter, name: &str, r: egui::Rect, color: egui::Color32) {
        let (Some(t), Some(i)) = (&self.sheet, self.at.get(name)) else { return };
        let color = if self.made.2 && !KEEP.contains(&name) { color } else { egui::Color32::from_white_alpha(color.a()) };
        // Whole pixels keep the lines sharp.
        let ppp = p.pixels_per_point();
        let min = egui::pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp);
        let n = (r.width() * ppp).round().clamp(1., 1024.) as u32;
        if n != self.made.0 {
            // So does a picture made for exactly this size.
            let (name, spec) = ICONS[*i];
            let mut other = self.other.borrow_mut();
            let t = other.entry((name, n)).or_insert_with(|| {
                let t = draw(name, spec, n, self.made.1, self.made.2);
                let img = egui::ColorImage::from_rgba_premultiplied([n as usize, n as usize], &t);
                p.ctx().load_texture(name, img, egui::TextureOptions::LINEAR)
            });
            let all = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.));
            p.image(t.id(), egui::Rect::from_min_size(min, egui::Vec2::splat(n as f32 / ppp)), all, color);
            return;
        }
        let rows = ICONS.len().div_ceil(COLS) as f32;
        let (x, y) = ((i % COLS) as f32, (i / COLS) as f32);
        let uv = egui::Rect::from_min_max(
            egui::pos2(x / COLS as f32, y / rows),
            egui::pos2((x + 1.) / COLS as f32, (y + 1.) / rows),
        );
        p.image(t.id(), egui::Rect::from_min_size(min, r.size()), uv, color);
    }
}

/// The program's icon for the window and the dock.
pub fn app_icon(size: u16) -> Vec<u8> {
    let spec = ICONS.iter().find(|i| i.0 == "logo").map_or("", |i| i.1);
    let t = picture(size, size, Affine::scale(size as f64 / 20.), &read(spec, false));
    // Plain alpha, as window systems want it.
    let mut v = t.rgba;
    for p in v.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            for c in &mut p[..3] {
                *c = (*c as u32 * 255 / a).min(255) as u8;
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_icons_read() {
        let mut seen = std::collections::HashSet::new();
        for (n, s) in ICONS {
            assert!(seen.insert(n), "{n} twice");
            for i in read(s, false) {
                assert!(!i.path.is_empty(), "{n}");
                assert!(i.fill.is_some() || i.line.is_some(), "{n}");
                for c in [i.fill, i.line.map(|l| l.0)].into_iter().flatten() {
                    assert_ne!(c, [255, 0, 255, 255], "{n}");
                }
            }
        }
    }
}
