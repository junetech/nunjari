// MD013(줄 길이)을 옮기되 글자 수 대신 터미널 표시 폭으로 재는 사용자 정의 규칙.
// 한글·한자·가나·전각 기호처럼 East Asian Width가 W 또는 F인 문자는 2칸, 나머지는 1칸.
// 옵션과 예외는 MD013과 같음: line_length, heading_line_length,
// code_block_line_length, code_blocks, tables, headings, strict, stern.
// 링크 참조 정의와 링크만 있는 줄은 strict가 아니면 검사하지 않음.
// MD013과 다른 점
// - 한 줄 안의 인라인 코드, 인라인 수식($...$), 링크는 공백이 있어도 나눌 수 없는 한 덩어리로 봄.
//   한국어는 링크 뒤에 조사를 붙여 써서 MD013의 '링크만 있는 줄' 예외가 잘 안 맞음
// - 줄바꿈이 가능한지 판단할 때 목록 기호(-, *, +, 1., 1), [ ])도 들여쓰기·인용처럼 접두어로 봄
// - 수식 블록($$ 펜스)은 코드 블록으로 봄. code_blocks와 code_block_line_length를 따름
"use strict";

const { displayWidth } = require("./display-width.cjs");

// 접두어를 제외하면 공백 없이 이어지는 한 덩어리만 남는 줄. MD013의 정규식에 목록 기호를 추가함
const notWrappableRe =
  /^(?:[#>\s]*(?:(?:[-*+]|\d{1,9}[.)])(?:\s+\[[ xX]\])?)?\s)?\S*$/;

const walk = (tokens, visit) => {
  for (const token of tokens) {
    visit(token);
    walk(token.children, visit);
  }
};

const addRange = (set, token) => {
  for (let n = token.startLine; n <= token.endLine; n++) {
    set.add(n);
  }
};

const option = (value, fallback) => (value === undefined ? fallback : !!value);

module.exports = {
  names: ["line-length-display-width"],
  description: "Line length by display width (CJK wide = 2 columns)",
  tags: ["line_length"],
  parser: "micromark",
  function: (params, onError) => {
    const config = params.config;
    const lineLength = Number(config.line_length || 80);
    const headingLength = Number(config.heading_line_length || lineLength);
    const codeLength = Number(config.code_block_line_length || lineLength);
    const strict = !!config.strict;
    const stern = !!config.stern;
    const includeCode = option(config.code_blocks, true);
    const includeTables = option(config.tables, true);
    const includeHeadings = option(config.headings, true);

    const headingLines = new Set();
    const codeLines = new Set();
    const tableLines = new Set();
    const definitionLines = new Set();
    const linkLines = new Set();
    const paragraphDataLines = new Set();
    const chunkSpans = new Map(); // 줄 번호 → 한 줄 안에 있는 인라인 코드·수식·링크의 [시작, 끝) 위치
    const addChunk = (token) => {
      if (token.startLine === token.endLine) {
        const spans = chunkSpans.get(token.startLine) || [];
        spans.push([token.startColumn - 1, token.endColumn - 1]);
        chunkSpans.set(token.startLine, spans);
      }
    };
    walk(params.parsers.micromark.tokens, (token) => {
      switch (token.type) {
        case "atxHeading":
        case "setextHeading":
          addRange(headingLines, token);
          break;
        case "codeFenced":
        case "codeIndented":
        case "mathFlow":
          addRange(codeLines, token);
          break;
        case "table":
          addRange(tableLines, token);
          break;
        case "definition":
          addRange(definitionLines, token);
          break;
        case "autolink":
        case "image":
        case "link":
        case "literalAutolink":
          addRange(linkLines, token);
          addChunk(token);
          break;
        case "codeText":
        case "mathText":
          addChunk(token);
          break;
        case "paragraph":
          // 링크만 있는 줄인지 판단하려고 링크 안의 글자를 제외하고 문단의 직접 자식인 텍스트만 셈
          for (const child of token.children) {
            if (child.type === "data") {
              addRange(paragraphDataLines, child);
            }
          }
          break;
        default:
          break;
      }
    });

    params.lines.forEach((line, index) => {
      const lineNumber = index + 1;
      const isHeading = headingLines.has(lineNumber);
      const inCode = codeLines.has(lineNumber);
      const inTable = tableLines.has(lineNumber);
      const linkOnly =
        linkLines.has(lineNumber) && !paragraphDataLines.has(lineNumber);
      const maxLength = inCode
        ? codeLength
        : isHeading
          ? headingLength
          : lineLength;
      // 인라인 코드는 안에서 줄을 바꾸면 내용이 달라지고, 인라인 수식은 GitHub에서
      // 렌더링되지 않음. 링크는 글자가 갈라지면 찾기 어려움. 그래서 공백 없는 한 덩어리로 봄.
      // 공백을 폭 1인 '_'로 바꿔 폭은 그대로 두고, 아래 덩어리 판정에만 씀
      let joined = line;
      for (const [from, to] of chunkSpans.get(lineNumber) || []) {
        joined =
          joined.slice(0, from) +
          joined.slice(from, to).replace(/\s/g, "_") +
          joined.slice(to);
      }
      // strict와 stern을 모두 끄면 마지막 낱말이 제한 안에서 시작하는 한 끝부분이 제한을 넘어도 허용함
      const text = strict || stern ? line : joined.replace(/\S*$/u, "#");
      if (
        maxLength > 0 &&
        (includeCode || !inCode) &&
        (includeTables || !inTable) &&
        (includeHeadings || !isHeading) &&
        !definitionLines.has(lineNumber) &&
        (strict ||
          (!(stern && notWrappableRe.test(joined)) && !linkOnly))
      ) {
        const width = displayWidth(text);
        if (width > maxLength) {
          onError({
            lineNumber,
            detail: `Expected: ${maxLength}; Actual: ${displayWidth(line)}`,
          });
        }
      }
    });
  },
};
