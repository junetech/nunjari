# Sample PDFs and TeX sources

Each example includes a PDF, its TeX source, and a compressed SyncTeX file.
Keep the three files together. From the repository root, open a pair with
`nunj samples/turned.tex samples/turned.pdf`. Hold `Ctrl` and click text in
either file to jump to the corresponding location in the other.

- [turned.tex](turned.tex) includes a wide table printed sideways. The first
  paragraph is the [PDF reference example](../README.md#markdown-pdf--tex).
- [korean.tex](korean.tex) contains Korean text and math.
- [paper.tex](paper.tex) is the TeX source for [paper.pdf](paper.pdf), which we
  used to [measure idle power](../vault/release-history.md#v020-유휴-전력).

## Fonts in the sample PDFs

The sample PDFs embed subsets of the fonts below. Each font has its own license.
Nunjari's MIT license grants no rights to the font files.

| PDF | Embedded font families |
| --- | --- |
| [korean.pdf](korean.pdf) | UnBatang (regular and bold), Latin Modern, Computer Modern |
| [paper.pdf](paper.pdf) | Computer Modern, CM-Super |
| [turned.pdf](turned.pdf) | Latin Modern |

## UnBatang and the embedding exception

We rely on the Un Fonts project's [font exception](UnFonts-COPYING.txt)
for the UnBatang subsets in `korean.pdf`. Under this exception, embedding the
font or unaltered parts of it does not by itself place a document under the GNU
GPL. The linked file includes the original exception and the full GNU GPL
version 2.

### Why the notices differ

- **2008-06-08.** The [KLDP release archive][release] contains the two fonts
  used here. Its `COPYING` file contains the GPL without the exception.
  The [CTAN package notes][ctan] also say there is no embedding exception.
- **2009-01-18 (UTC).** In the [project's CVS archive][cvs], maintainer
  `wkpark` added the exception to `un-fonts/COPYING` in revision `1.2`.
  The log entry reads “the font exception notice added”.
- **2011-06-06.** The [project wiki][wiki] records “with font exception”
  in `data/text/License` and links to the [GNU font FAQ][faq].
  The front page, last revised on 2012-12-29, explicitly covers commercial
  and noncommercial use of embedded fonts in documents and images.

We apply the later project-wide notice to these fonts because the project
continued to offer this [core release][releases] and the wiki lists no version
restrictions. This is our interpretation of the records. We found no explicit
mention of the 2008 release in the exception.

### Which fonts were checked

Both embedded fonts report `Version 1.02` and
`Copyright © 1998-2008 by Koaunghi Un`. The MiKTeX files used for comparison
matched the following files in `2607-un-fonts-core-1.0.2-080608.tar.gz`
byte for byte.

| Release member | SHA-256 |
| --- | --- |
| `un-fonts/UnBatang.ttf` | `5066e52d247568acc6c2984f41d8f7e3c20e28f19f0d8acda9d33027be91e991` |
| `un-fonts/UnBatangBold.ttf` | `4443d5c8ca7f1562ee3b5e22652e2c0d90c360948fc5f8998a98600d25631a8e` |

Every nonempty TrueType glyph in the two subsets matched a glyph in the
corresponding release font after accounting for padding and renumbered
references in composite glyphs.

| Commit introducing the PDF revision | Regular glyphs matched | Bold glyphs matched |
| --- | --- | --- |
| `985950d` | 300/300 | 61/61 |
| `ac0b022` | 790/790 | 103/103 |
| `abad767` | 789/789 | 103/103 |

[korean.tex](korean.tex) loads `kotex` without naming a font. Different TeX
installations can select different fonts. After rebuilding, run
`pdffonts samples/korean.pdf` from the repository root to see which fonts the
PDF embeds.

### How to verify the archived license

In the [CVS archive][cvs], extract `unfonts/un-fonts/COPYING,v` and check
out revision `1.2` with an RCS reader. Compare the result with
[UnFonts-COPYING.txt](UnFonts-COPYING.txt) using LF line endings.
The [wiki archive][wiki] also contains the page histories in
`data/text/RCS/License,v` and `data/text/RCS/FrontPage,v`.

The following excerpt is from the 저작권 (Copyright) section of
`data/text/FrontPage`, revision `1.4`. Line breaks follow the original.

```text
은글꼴의 저작권은 GPL + (문서/이미지에 대한)embed 예외 조항이 포함되어
은글꼴을 사용한 출판 및 디자인에 대해 상업용,비상업용 목적으로 사용하는 데에 아무런 문제가 없습니다.
```

| Evidence | SHA-256 |
| --- | --- |
| CVS member `unfonts/un-fonts/COPYING,v` | `15f190dad1a5ea149d076a1e0109976881e2dbcd6090b0a447abf3bcfebe8f9a` |
| `UnFonts-COPYING.txt` (revision `1.2`, LF) | `fdf69bc2e67133605c59b96c5547c5d774b60e12ff1c07e115dbde34df8ec852` |
| `unfonts-moni-wiki-data.tar.bz2` | `d7b7181e8ca33722e655664248d4e80bf90ccff1824738f0cd95dab875cc9656` |

## Other fonts

- [Computer Modern][ams] Type 1 fonts are distributed with AMSFonts under
  the [SIL Open Font License][ofl].
- [Latin Modern][lm] is distributed under the GUST Font License.
- [CM-Super][cm] is distributed under the GNU GPL version 2 or later with
  an explicit exception for embedding in PDF and PostScript documents.

[release]: https://kldp.net/unfonts/release/2607-un-fonts-core-1.0.2-080608.tar.gz
[releases]: https://kldp.net/unfonts/release/
[ctan]: https://ctan.org/tex-archive/fonts/unfonts-core
[cvs]: https://kldp.net/unfonts/unfonts-scmroot.tar.gz
[wiki]: https://kldp.net/unfonts/unfonts-moni-wiki-data.tar.bz2
[faq]: https://www.gnu.org/licenses/gpl-faq.html#FontException
[ams]: https://ctan.org/pkg/amsfonts
[ofl]: https://openfontlicense.org/open-font-license-official-text/
[lm]: https://ctan.org/pkg/lm
[cm]: https://ctan.org/tex-archive/fonts/ps-type1/cm-super/
