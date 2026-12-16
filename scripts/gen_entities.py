#!/usr/bin/env python3
"""Generate crates/crystal-html/src/entities.rs.

Downloads the WHATWG named character reference table (entities.json) and
emits a sorted, zero-dependency Rust lookup table. If the download fails,
falls back to a curated subset of common entities so the build never breaks.
"""
import json
import os
import sys
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
OUT_PATH = os.path.normpath(os.path.join(HERE, "..", "crates", "crystal-html", "src", "entities.rs"))
URL = "https://html.spec.whatwg.org/multipage/entities.json"

# Curated fallback (~170 most common entities), used only when offline.
FALLBACK = {
    "nbsp": " ", "iexcl": "¡", "cent": "¢", "pound": "£", "curren": "¤", "yen": "¥",
    "brvbar": "¦", "sect": "§", "uml": "¨", "copy": "©", "ordf": "ª", "laquo": "«",
    "not": "¬", "shy": "­", "reg": "®", "macr": "¯", "deg": "°", "plusmn": "±",
    "sup2": "²", "sup3": "³", "acute": "´", "micro": "µ", "para": "¶", "middot": "·",
    "cedil": "¸", "sup1": "¹", "ordm": "º", "raquo": "»", "frac14": "¼", "frac12": "½",
    "frac34": "¾", "iquest": "¿", "Agrave": "À", "Aacute": "Á", "Acirc": "Â", "Atilde": "Ã",
    "Auml": "Ä", "Aring": "Å", "AElig": "Æ", "Ccedil": "Ç", "Egrave": "È", "Eacute": "É",
    "Ecirc": "Ê", "Euml": "Ë", "Igrave": "Ì", "Iacute": "Í", "Icirc": "Î", "Iuml": "Ï",
    "ETH": "Ð", "Ntilde": "Ñ", "Ograve": "Ò", "Oacute": "Ó", "Ocirc": "Ô", "Otilde": "Õ",
    "Ouml": "Ö", "times": "×", "Oslash": "Ø", "Ugrave": "Ù", "Uacute": "Ú", "Ucirc": "Û",
    "Uuml": "Ü", "Yacute": "Ý", "THORN": "Þ", "szlig": "ß", "agrave": "à", "aacute": "á",
    "acirc": "â", "atilde": "ã", "auml": "ä", "aring": "å", "aelig": "æ", "ccedil": "ç",
    "egrave": "è", "eacute": "é", "ecirc": "ê", "euml": "ë", "igrave": "ì", "iacute": "í",
    "icirc": "î", "iuml": "ï", "eth": "ð", "ntilde": "ñ", "ograve": "ò", "oacute": "ó",
    "ocirc": "ô", "otilde": "õ", "ouml": "ö", "divide": "÷", "oslash": "ø", "ugrave": "ù",
    "uacute": "ú", "ucirc": "û", "uuml": "ü", "yacute": "ý", "thorn": "þ", "yuml": "ÿ",
    "quot": "\"", "amp": "&", "apos": "'", "lt": "<", "gt": ">",
    "OElig": "Œ", "oelig": "œ", "Scaron": "Š", "scaron": "š", "Yuml": "Ÿ",
    "fnof": "ƒ", "circ": "ˆ", "tilde": "˜", "ensp": " ", "emsp": " ", "thinsp": " ",
    "zwnj": "‌", "zwj": "‍", "lrm": "‎", "rlm": "‏", "ndash": "–", "mdash": "—",
    "lsquo": "‘", "rsquo": "’", "sbquo": "‚", "ldquo": "“", "rdquo": "”", "bdquo": "„",
    "dagger": "†", "Dagger": "‡", "bull": "•", "hellip": "…", "permil": "‰",
    "prime": "′", "Prime": "″", "lsaquo": "‹", "rsaquo": "›", "oline": "‾",
    "frasl": "⁄", "euro": "€", "image": "ℑ", "weierp": "℘", "real": "ℜ", "trade": "™",
    "alefsym": "ℵ", "larr": "←", "uarr": "↑", "rarr": "→", "darr": "↓", "harr": "↔",
    "crarr": "↵", "lArr": "⇐", "uArr": "⇑", "rArr": "⇒", "dArr": "⇓", "hArr": "⇔",
    "forall": "∀", "part": "∂", "exist": "∃", "empty": "∅", "nabla": "∇", "isin": "∈",
    "notin": "∉", "ni": "∋", "prod": "∏", "sum": "∑", "minus": "−", "lowast": "∗",
    "radic": "√", "prop": "∝", "infin": "∞", "ang": "∠", "and": "∧", "or": "∨",
    "cap": "∩", "cup": "∪", "int": "∫", "there4": "∴", "sim": "∼", "cong": "≅",
    "asymp": "≈", "ne": "≠", "equiv": "≡", "le": "≤", "ge": "≥", "sub": "⊂",
    "sup": "⊃", "nsub": "⊄", "sube": "⊆", "supe": "⊇", "oplus": "⊕", "otimes": "⊗",
    "perp": "⊥", "sdot": "⋅", "lceil": "⌈", "rceil": "⌉", "lfloor": "⌊", "rfloor": "⌋",
    "lang": "〈", "rang": "〉", "loz": "◊", "spades": "♠", "clubs": "♣", "hearts": "♥",
    "diams": "♦", "Alpha": "Α", "Beta": "Β", "Gamma": "Γ", "Delta": "Δ", "Epsilon": "Ε",
    "Zeta": "Ζ", "Eta": "Η", "Theta": "Θ", "Iota": "Ι", "Kappa": "Κ", "Lambda": "Λ",
    "Mu": "Μ", "Nu": "Ν", "Xi": "Ξ", "Omicron": "Ο", "Pi": "Π", "Rho": "Ρ",
    "Sigma": "Σ", "Tau": "Τ", "Upsilon": "Υ", "Phi": "Φ", "Chi": "Χ", "Psi": "Ψ",
    "Omega": "Ω", "alpha": "α", "beta": "β", "gamma": "γ", "delta": "δ", "epsilon": "ε",
    "zeta": "ζ", "eta": "η", "theta": "θ", "iota": "ι", "kappa": "κ", "lambda": "λ",
    "mu": "μ", "nu": "ν", "xi": "ξ", "omicron": "ο", "pi": "π", "rho": "ρ",
    "sigmaf": "ς", "sigma": "σ", "tau": "τ", "upsilon": "υ", "phi": "φ", "chi": "χ",
    "psi": "ψ", "omega": "ω",
}


def fetch_table():
    try:
        req = urllib.request.Request(URL, headers={"User-Agent": "crystal-build/0.2.0"})
        with urllib.request.urlopen(req, timeout=30) as resp:
            data = json.load(resp)
        # entities.json keys include the leading '&'; the tokenizer matches
        # on the part after '&', so strip it here.
        table = {name[1:]: "".join(chr(cp) for cp in v["codepoints"]) for name, v in data.items()}
        return table, "the complete WHATWG named character reference table (entities.json)"
    except Exception as exc:  # offline sandbox: build must not break
        print(f"warning: could not download {URL} ({exc}); using curated fallback subset",
              file=sys.stderr)
        return {k + ";": v for k, v in FALLBACK.items()}, \
            "a curated fallback subset from scripts/gen_entities.py (WHATWG table unavailable)"


def rust_escape(s):
    out = []
    for ch in s:
        if ch == '"':
            out.append('\\"')
        elif ch == '\\':
            out.append('\\\\')
        elif 0x20 <= ord(ch) <= 0x7E:
            out.append(ch)
        else:
            out.append("\\u{%X}" % ord(ch))
    return "".join(out)


def main():
    table, source = fetch_table()
    items = sorted(table.items())
    max_len = max(len(name) for name, _ in items)
    lines = [
        "//! Named character reference table for the HTML5 tokenizer.",
        "//!",
        f"//! GENERATED by scripts/gen_entities.py from {source}.",
        "//! Do not edit by hand — rerun `python3 scripts/gen_entities.py` instead.",
        "",
        "/// `(name, replacement)` pairs, sorted by name for binary search.",
        "/// Names include the trailing semicolon for semicolon-form entities.",
        "pub static ENTITIES: &[(&str, &str)] = &[",
    ]
    for name, value in items:
        lines.append(f'    ("{rust_escape(name)}", "{rust_escape(value)}"),')
    lines += [
        "];",
        "",
        "/// Length of the longest entity name in the table (including `;`).",
        f"pub const MAX_ENTITY_NAME_LEN: usize = {max_len};",
        "",
        "/// Exact-match lookup of one entity name (e.g. `\"amp;\"` -> `\"&\"`).",
        "pub fn lookup(name: &str) -> Option<&'static str> {",
        "    match ENTITIES.binary_search_by(|probe| probe.0.cmp(name)) {",
        "        Ok(i) => Some(ENTITIES[i].1),",
        "        Err(_) => None,",
        "    }",
        "}",
        "",
    ]
    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    with open(OUT_PATH, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(lines))
    print(f"wrote {OUT_PATH}: {len(items)} entities, longest name {max_len} chars")


if __name__ == "__main__":
    main()
