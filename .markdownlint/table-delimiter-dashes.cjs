// 표 구분행의 칸마다 대시를 3개로 맞추는 사용자 정의 규칙.
// 정렬 표시(:)는 그대로 두고 대시만 바꿈. 예: '| ------ | :-: |' → '| --- | :---: |'
"use strict";

const DASHES = "---";

const walk = (tokens, visit) => {
  for (const token of tokens) {
    visit(token);
    walk(token.children, visit);
  }
};

module.exports = {
  names: ["table-delimiter-dashes"],
  description: "Table delimiter cells use exactly three dashes",
  tags: ["table"],
  parser: "micromark",
  function: (params, onError) => {
    walk(params.parsers.micromark.tokens, (token) => {
      if (token.type !== "tableDelimiterFiller" || token.text === DASHES) {
        return;
      }
      onError({
        lineNumber: token.startLine,
        detail: `Expected: ${DASHES.length}; Actual: ${token.text.length}`,
        range: [token.startColumn, token.text.length],
        fixInfo: {
          editColumn: token.startColumn,
          deleteCount: token.text.length,
          insertText: DASHES,
        },
      });
    });
  },
};
