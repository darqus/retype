//! Legacy X11 keysym to character conversion.
//!
//! Latin-1 keysyms are their Unicode code points and `0x01000000 + cp`
//! is the explicit Unicode form. Older script-specific keysyms (Cyrillic,
//! Greek, Latin-2/3/4, Arabic, Hebrew, ...) need the table below.
//!
//! The table was generated from the `xkb_keysym_to_utf32` mapping of
//! libxkbcommon (the xorgproto keysym tables): every maximal run of
//! consecutive keysyms that maps to a printable character became one
//! (start, string) entry. Control characters are skipped. Do not edit it
//! by hand.

use x11rb::protocol::xproto::Keysym;

/// Convert an X11 keysym to the character it produces.
pub(crate) fn keysym_char(keysym: Keysym) -> Option<char> {
    match keysym {
        // Latin-1 keysyms are Unicode code points.
        0x0020..=0x007e | 0x00a0..=0x00ff => return char::from_u32(keysym),
        // Explicit Unicode keysyms.
        0x0100_0000..=0x0110_ffff => return char::from_u32(keysym & 0x00ff_ffff),
        _ => {}
    }
    // Runs of consecutive legacy keysyms, sorted by start.
    const RUNS: &[(u32, &str)] = &[
        (0x01a1, "Ą˘Ł"),
        (0x01a5, "ĽŚ"),
        (0x01a9, "ŠŞŤŹ"),
        (0x01ae, "ŽŻ"),
        (0x01b1, "ą˛ł"),
        (0x01b5, "ľśˇ"),
        (0x01b9, "šşťź˝žżŔ"),
        (0x01c3, "Ă"),
        (0x01c5, "ĹĆ"),
        (0x01c8, "Č"),
        (0x01ca, "Ę"),
        (0x01cc, "Ě"),
        (0x01cf, "ĎĐŃŇ"),
        (0x01d5, "Ő"),
        (0x01d8, "ŘŮ"),
        (0x01db, "Ű"),
        (0x01de, "Ţ"),
        (0x01e0, "ŕ"),
        (0x01e3, "ă"),
        (0x01e5, "ĺć"),
        (0x01e8, "č"),
        (0x01ea, "ę"),
        (0x01ec, "ě"),
        (0x01ef, "ďđńň"),
        (0x01f5, "ő"),
        (0x01f8, "řů"),
        (0x01fb, "ű"),
        (0x01fe, "ţ˙"),
        (0x02a1, "Ħ"),
        (0x02a6, "Ĥ"),
        (0x02a9, "İ"),
        (0x02ab, "ĞĴ"),
        (0x02b1, "ħ"),
        (0x02b6, "ĥ"),
        (0x02b9, "ı"),
        (0x02bb, "ğĵ"),
        (0x02c5, "ĊĈ"),
        (0x02d5, "Ġ"),
        (0x02d8, "Ĝ"),
        (0x02dd, "ŬŜ"),
        (0x02e5, "ċĉ"),
        (0x02f5, "ġ"),
        (0x02f8, "ĝ"),
        (0x02fd, "ŭŝ"),
        (0x03a2, "ĸŖ"),
        (0x03a5, "ĨĻ"),
        (0x03aa, "ĒĢŦ"),
        (0x03b3, "ŗ"),
        (0x03b5, "ĩļ"),
        (0x03ba, "ēģŧŊ"),
        (0x03bf, "ŋĀ"),
        (0x03c7, "Į"),
        (0x03cc, "Ė"),
        (0x03cf, "Ī"),
        (0x03d1, "ŅŌĶ"),
        (0x03d9, "Ų"),
        (0x03dd, "ŨŪ"),
        (0x03e0, "ā"),
        (0x03e7, "į"),
        (0x03ec, "ė"),
        (0x03ef, "ī"),
        (0x03f1, "ņōķ"),
        (0x03f9, "ų"),
        (0x03fd, "ũū"),
        (0x047e, "‾"),
        (0x04a1, "。「」、・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン゛゜"),
        (0x05ac, "،"),
        (0x05bb, "؛"),
        (0x05bf, "؟"),
        (0x05c1, "ءآأؤإئابةتثجحخدذرزسشصضطظعغ"),
        (0x05e0, "ـفقكلمنهوىيًٌٍَُِّْ"),
        (0x06a1, "ђѓёєѕіїјљњћќґўџ№ЂЃЁЄЅІЇЈЉЊЋЌҐЎЏюабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ"),
        (0x07a1, "ΆΈΉΊΪ"),
        (0x07a7, "ΌΎΫ"),
        (0x07ab, "Ώ"),
        (0x07ae, "΅―"),
        (0x07b1, "άέήίϊΐόύϋΰώ"),
        (0x07c1, "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡΣ"),
        (0x07d4, "ΤΥΦΧΨΩ"),
        (0x07e1, "αβγδεζηθικλμνξοπρσςτυφχψω"),
        (0x08a1, "⎷┌─⌠⌡│⎡⎣⎤⎦⎛⎝⎞⎠⎨⎬"),
        (0x08bc, "≤≠≥∫∴∝∞"),
        (0x08c5, "∇"),
        (0x08c8, "∼≃"),
        (0x08cd, "⇔⇒≡"),
        (0x08d6, "√"),
        (0x08da, "⊂⊃∩∪∧∨"),
        (0x08ef, "∂"),
        (0x08f6, "ƒ"),
        (0x08fb, "←↑→↓"),
        (0x09e0, "◆▒␉␌␍␊"),
        (0x09e8, "␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│"),
        (0x0aa1, "        —–"),
        (0x0aac, "␣"),
        (0x0aae, "…‥⅓⅔⅕⅖⅗⅘⅙⅚℅"),
        (0x0abb, "‒⟨.⟩"),
        (0x0ac3, "⅛⅜⅝⅞"),
        (0x0ac9, "™☓"),
        (0x0acc, "◁▷○▯‘’“”℞‰′″"),
        (0x0ad9, "✝"),
        (0x0adb, "▬◀▶●▮◦▫▭△▽☆•▪▲▼☜☞♣♦♥"),
        (0x0af0, "✠†‡✓✗♯♭♂♀☎⌕℗‸‚„"),
        (0x0ba3, "<"),
        (0x0ba6, ">"),
        (0x0ba8, "∨∧"),
        (0x0bc0, "¯"),
        (0x0bc2, "⊤∩⌊"),
        (0x0bc6, "_"),
        (0x0bca, "∘"),
        (0x0bcc, "⎕"),
        (0x0bce, "⊥○"),
        (0x0bd3, "⌈"),
        (0x0bd6, "∪"),
        (0x0bd8, "⊃"),
        (0x0bda, "⊂"),
        (0x0bdc, "⊣"),
        (0x0bfc, "⊢"),
        (0x0cdf, "‗אבגדהוזחטיךכלםמןנסעףפץצקרשת"),
        (0x0da1, "กขฃคฅฆงจฉชซฌญฎฏฐฑฒณดตถทธนบปผฝพฟภมยรฤลฦวศษสหฬอฮฯะัาำิีึืฺุู"),
        (0x0dde, "฾฿เแโใไๅๆ็่้๊๋์ํ"),
        (0x0df0, "๐๑๒๓๔๕๖๗๘๙"),
        (0x0ea1, "ㄱㄲㄳㄴㄵㄶㄷㄸㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅃㅄㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣᆨᆩᆪᆫᆬᆭᆮᆯᆰᆱᆲᆳᆴᆵᆶᆷᆸᆹᆺᆻᆼᆽᆾᆿᇀᇁᇂㅭㅱㅸㅿㆁㆄㆆㆍㆎᇫᇰᇹ"),
        (0x0eff, "₩"),
        (0x13bc, "ŒœŸ"),
        (0x20ac, "€"),
        (0xff80, " "),
        (0xffaa, "*+,-./0123456789"),
        (0xffbd, "="),
    ];
    let index = RUNS.partition_point(|(start, _)| *start <= keysym);
    let (start, chars) = RUNS.get(index.checked_sub(1)?)?;
    chars.chars().nth((keysym - start) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_legacy_keysyms() {
        assert_eq!(keysym_char(0x61), Some('a'));
        assert_eq!(keysym_char(0xf6), Some('ö'));
        assert_eq!(keysym_char(0x20ac), Some('€'));
        assert_eq!(keysym_char(0x0100_0436), Some('ж'));
        assert_eq!(keysym_char(0x06c1), Some('а'));
        assert_eq!(keysym_char(0x6ca), Some('й'));
        assert_eq!(keysym_char(0x7e1), Some('α'));
        assert_eq!(keysym_char(0x1a1), Some('Ą'));
        // Dead keys and modifiers are not characters.
        assert_eq!(keysym_char(0xfe52), None);
        assert_eq!(keysym_char(0xffe1), None);
        assert_eq!(keysym_char(0x100), None);
    }
}
