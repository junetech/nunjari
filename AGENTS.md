# Natjang 문서 작성 지침

## Markdown 작성 규칙

Markdown 파일을 작성하거나 수정할 때는 `.markdownlint-cli2.jsonc`를 따릅니다.

- 본문 한 줄의 표시 폭은 80칸을 넘지 않도록 합니다. 한글은 한 글자를 2칸으로
  셉니다. 제목, 표, 코드 블록, 수식 블록은 줄 길이 검사에서 제외합니다.
- 글머리 기호는 `-`, 기울임은 `*`, 굵은 글씨는 `**`를 씁니다.
  제목은 단계에 맞게 `#`으로 표시합니다.
- 표 구분행은 각 칸에 대시를 세 개씩 씁니다. 공백으로 열을 맞추지 않습니다.
- 문법 문자를 글자 그대로 쓸 때는 필요에 따라 앞에 `\`를 붙입니다.
  예를 들어 범위는 `10\~20`, 금액은 `\$9.99`로 씁니다.
- 명령, 식별자, 경로는 인라인 코드로 감쌉니다. 인라인 코드 안에서는 문법 문자를
  그대로 씁니다. 단, 표 안에서 세로줄을 표시하려면 인라인 코드 안에서도 세로줄
  앞에 역슬래시를 붙여 `\|`로 씁니다.
- 인라인 수식에서 별표는 `\ast`로 씁니다. 강조한 구절이 문장부호로 끝나고
  바로 뒤에 조사가 붙으면 조사까지 강조 범위에 넣습니다.

## Markdown 검사

저장소 루트에서 실행합니다. Node.js와 `markdownlint-cli2`가 필요합니다.
처음 한 번 아래 명령으로 보조 도구의 의존성을 설치합니다.

```powershell
npm ci --prefix .markdownlint/tools
```

아래 명령에서 예시 경로를 수정한 파일의 경로로 바꿔 실행합니다.

```powershell
node .markdownlint/tools/reflow.mjs vault/natjang-plan.md
markdownlint-cli2 vault/natjang-plan.md
```

`reflow.mjs`는 줄 길이 제한을 넘은 문단의 줄바꿈을 조정합니다. 렌더링 결과가
달라지면 파일을 저장하지 않습니다. 남은 오류를 고친 뒤 다시 검사합니다.

줄바꿈만 바꾸는 등 표시 결과가 같아야 할 때는 아래 명령으로 수정 전후를
비교합니다. 기본 비교 대상은 `HEAD`입니다. 새 문서는 비교에서 빠지므로 검사한
파일 수를 확인합니다.

```powershell
node .markdownlint/tools/render-diff.mjs vault/natjang-plan.md
```

저장소 전체를 검사할 때는 `markdownlint-cli2 "**/*.md"`를 실행합니다.
