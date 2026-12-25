// 글자 그대로 쓴 Markdown 기호가 의도치 않게 서식으로 해석될 수 있는 곳을 검사함
// 관련 표기 예시는 AGENTS.md의 "Markdown 작성 규칙" 참고.
// 렌더링 기준은 GitHub(GFM, $ 수식)이고, markdownlint가 못 읽는 것(~ 하나짜리 취소선)은 글자에서 직접 찾음.
// \만 붙이면 되는 것(~, $, 글자로 쓴 *·_, <태그 아닌 것>, 연도 번호 목록, 뜻하지 않은 링크)은
// markdownlint-cli2 --fix로 고칠 수 있음. 강조와 수식 안의 *는 손으로 고침.
"use strict";

const HTML_TAGS = new Set(
  ("a abbr address article aside audio b bdi bdo blockquote body br button canvas caption cite code col colgroup " +
    "data dd del details dfn dialog div dl dt em embed fieldset figcaption figure font footer form h1 h2 h3 h4 h5 h6 " +
    "head header hr html i iframe img input ins kbd label legend li link main map mark meta meter nav noscript object " +
    "ol optgroup option output p param picture pre progress q rp rt ruby s samp script section select small source " +
    "span strong style sub summary sup table tbody td template textarea tfoot th thead time title tr track u ul var " +
    "video wbr center math svg path").split(" "),
);

// 다음 유형의 상위 토큰 안에 있는 data는 본문 검사에서 제외함
const NOT_TEXT = /^(?:resourceDestination|resourceTitle|definition|autolink|literalAutolink|htmlFlow|code|math)/;

const isWordChar = (c) => c !== undefined && /[\p{L}\p{N}]/u.test(c);
const isPunct = (c) => c !== undefined && /[\p{P}\p{S}]/u.test(c);
const isSpace = (c) => c === undefined || /\s/.test(c);

// 금액처럼 보이는 인라인 수식: 숫자로 시작하고, 한글이나 영어 낱말이 들어 있고, TeX 명령이 없음.
const looksLikeMoney = (inner) =>
  /^\s*\d/.test(inner) && !inner.includes("\\") && (/[가-힣]/.test(inner) || /[a-z]{3,}/.test(inner));

// 링크 주소가 URL·경로처럼 보이지 않으면 글이 링크가 된 것으로 봄: [k](n_[k]), [...](10), [a](t+1).
const looksLikeAccidentalDestination = (dest) =>
  /^\d+$/.test(dest) || /[[\]]/.test(dest) || (/[+*=]/.test(dest) && !/[/.]/.test(dest));

module.exports = {
  names: ["markdown-syntax-chars"],
  description: "Markdown syntax characters used as text, or text that became syntax by accident",
  tags: ["characters"],
  parser: "micromark",
  function: (params, onError) => {
    const lines = params.lines;
    const report = (lineNumber, column, detail, fix) =>
      onError({
        lineNumber,
        detail,
        context: lines[lineNumber - 1].slice(Math.max(0, column - 11), column + 10),
        range: [column, 1],
        fixInfo: fix ? { editColumn: column, insertText: "\\" } : undefined,
      });

    const visit = (tokens, ancestors) => {
      for (const token of tokens) {
        const inText = !ancestors.some((t) => NOT_TEXT.test(t.type));
        const line = lines[token.startLine - 1];
        const col = token.startColumn;

        if (token.type === "data" && inText) {
          const text = token.text;
          for (let k = 0; k < text.length; k++) {
            const ch = text[k];
            const c = col + k; // 1-based column of ch
            const prev = line[c - 2];
            const next = line[c];
            if (ch === "~") {
              if (prev === "~" || next === "~") continue; // ~~취소선~~은 의도한 것
              report(token.startLine, c, "물결표를 그대로 표시하려면 \\~로 쓰세요.", true);
            } else if (ch === "$") {
              report(token.startLine, c, "달러 기호를 그대로 표시하려면 \\$로 쓰세요. 한 문단에 달러 기호가 두 개 있으면 그 사이의 글이 수식으로 해석될 수 있습니다.", true);
            }
          }
          // 짝을 찾지 못한 강조 기호는 따로 떨어진 data로 남음.
          if (/^(?:\*+|_+)$/.test(text)) {
            const prev = line[col - 2];
            const next = line[col - 1 + text.length];
            if (text[0] === "_" && isWordChar(prev) && isWordChar(next)) {
              // 낱말 안의 _(x_y)는 문법이 아님
            } else if (!isSpace(prev) && isPunct(prev) && isWordChar(next)) {
              report(token.startLine, col,
                `문장부호 뒤의 ${text}로 강조가 끝나지 않습니다. **속성(promise)이**처럼 조사까지 강조 범위에 넣으세요.`, false);
            } else if (text.length === 1) {
              report(token.startLine, col, `${text} 기호를 그대로 표시하려면 \\${text}로 쓰세요.`, true);
            } else {
              report(token.startLine, col, `짝이 없는 ${text}입니다. 강조하려면 반대쪽에도 같은 기호를 붙이세요. 기호를 그대로 표시하려면 앞에 역슬래시를 붙이세요.`, false);
            }
          }
        }

        if (token.type === "emphasis" && inText && token.text[0] === "*" && token.text[1] !== "*") {
          // a*b*c, J*를 … J*: 낱말에 붙은 *가 기울임 짝이 된 것
          if (isWordChar(line[col - 2])) {
            report(token.startLine, col, "낱말에 붙은 별표가 기울임 기호로 해석됩니다. 별표를 그대로 표시하려면 \\*로 쓰세요.", false);
          }
        }

        if (token.type === "mathText") {
          const inner = token.text.replace(/^\$+|\$+$/g, "");
          if (looksLikeMoney(inner)) {
            report(token.startLine, col, "달러 기호 사이의 글이 수식으로 해석됩니다. 금액을 표시하려면 달러 기호를 \\$로 쓰세요.", false);
          } else if (inner.includes("*")) {
            report(token.startLine, col, "수식 안의 별표는 \\ast로 쓰세요. GitHub에서 별표가 기울임 기호로 해석될 수 있습니다.", false);
          }
        }

        if (token.type === "htmlText") {
          const name = (token.text.match(/^<\/?([A-Za-z][A-Za-z0-9-]*)/) || [])[1];
          if (name && !HTML_TAGS.has(name.toLowerCase())) {
            report(token.startLine, col, `${token.text} 부분이 HTML 태그로 해석됩니다. 그대로 표시하려면 여는 꺾쇠를 \\<로 쓰세요.`, true);
          }
        }

        if (token.type === "listItemValue" && Number(token.text) >= 1000) {
          // 2026. 10. 2 같은 날짜가 번호 목록이 된 것. 마침표 앞에 \를 붙임
          const marker = line[col - 1 + token.text.length];
          report(token.startLine, col + token.text.length,
            `숫자가 목록 번호로 해석됩니다. 일반 텍스트로 표시하려면 목록 기호 앞에 역슬래시를 붙이세요. 예: ${token.text}\\${marker}`, true);
        }

        if (token.type === "resourceDestinationString" && looksLikeAccidentalDestination(token.text)) {
          const link = [...ancestors].reverse().find((t) => t.type === "link" || t.type === "image");
          if (link && link.type === "link") {
            report(link.startLine, link.startColumn, `${link.text} 부분이 링크로 해석됩니다. 그대로 표시하려면 여는 대괄호를 \\[로 쓰세요.`, true);
          }
        }

        visit(token.children, [...ancestors, token]);
      }
    };
    visit(params.parsers.micromark.tokens, []);
  },
};
