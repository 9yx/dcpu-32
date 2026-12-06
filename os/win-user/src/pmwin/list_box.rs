pub const WC_LISTBOX: usize = 0xffff_0007;

pub const LS_MULTIPLESEL: u32 = 1;
pub const LS_OWNERDRAW: u32 = 2;
pub const LS_NOADJUSTPOS: u32 = 4;
pub const LS_HORZSCROLL: u32 = 8;

pub const LN_SELECT: u16 = 1;
pub const LN_SETFOCUS: u16 = 2;
pub const LN_KILLFOCUS: u16 = 3;
pub const LN_SCROLL: u16 = 4;
pub const LN_ENTER: u16 = 5;

pub const LIT_NONE: i16 = -1;
pub const LIT_FIRST: i16 = -1;
pub const LIT_END: i16 = -1;
pub const LIT_MEMERROR: i16 = -2;
pub const LIT_ERROR: i16 = -3;
pub const LIT_SORTASCENDING: i16 = -2;
pub const LIT_SORTDESCENDING: i16 = -3;

pub const LSS_SUBSTRING: u16 = 1;
pub const LSS_PREFIX: u16 = 2;
pub const LSS_CASESENSITIVE: u16 = 4;

pub const LM_QUERYITEMCOUNT: u32 = 0x160;
pub const LM_INSERTITEM: u32 = 0x161;
pub const LM_SETTOPINDEX: u32 = 0x162;
pub const LM_DELETEITEM: u32 = 0x163;
pub const LM_SELECTITEM: u32 = 0x164;
pub const LM_QUERYSELECTION: u32 = 0x165;
pub const LM_SETITEMTEXT: u32 = 0x166;
pub const LM_QUERYITEMTEXTLENGTH: u32 = 0x167;
pub const LM_QUERYITEMTEXT: u32 = 0x168;
pub const LM_SETITEMHANDLE: u32 = 0x169;
pub const LM_QUERYITEMHANDLE: u32 = 0x16a;
pub const LM_SEARCHSTRING: u32 = 0x16b;
pub const LM_SETITEMHEIGHT: u32 = 0x16c;
pub const LM_QUERYTOPINDEX: u32 = 0x16d;
pub const LM_DELETEALL: u32 = 0x16e;
