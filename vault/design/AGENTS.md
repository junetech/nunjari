# 기능별 설계 색인

[개발 문서 색인](../AGENTS.md) ·
[단계별 목차](../nunjari-plan.md#단계별-설계와-검증)

## 기능별 문서

| 문서 | 주요 항목 |
| --- | --- |
| [문서와 이미지 보기](documents.md) | [PDF 화면](documents.md#pdf-화면), [텍스트와 구문 강조](documents.md#2단계-로컬-텍스트-뷰어), [Markdown](documents.md#3단계-로컬-markdown-렌더러), [웹과 메일 링크](documents.md#웹과-메일-링크-확인), [이미지](documents.md#18단계-이미지), [SVG](documents.md#18-3-svg) |
| [파일 목록과 파일 찾기](files.md) | [표시 규칙](files.md#파일-목록), [TeX 출력 PDF](files.md#tex-출력-pdf-자동-표시), [파일 메뉴](files.md#파일-메뉴와-단축키), [모든 파일 표시](files.md#모든-파일-표시), [이름과 경로 검색](files.md#8-3-이름이나-경로로-파일-찾기) |
| [Git 변경 내용 보기](git.md) | [diff 표시와 이동](git.md#4단계-로컬-git-diff-보기), [자동 새로 고침](git.md#14단계-diff-자동-새로-고침), [보던 상태 유지](git.md#14-3-보던-상태-유지) |
| [SSH 서버 파일 읽기와 감시](remote.md) | [연결 방식](remote.md#ssh-연결-방식), [파일 읽기와 감시](remote.md#5-3-서버-파일-읽기와-감시), [뷰어별 서버 기능](remote.md#5-4-뷰어별-서버-기능) |
| [창과 탭, 화면 설정](workspace.md) | [탭 복원](workspace.md#6-1-탭-복원), [서버 폴더 열기](workspace.md#6-4-서버-폴더-열기), [테마와 크기](workspace.md#7단계-테마-글꼴-크기), [화면 분할](workspace.md#10단계-화면-분할과-칸별-탭-관리), [글꼴과 설정 파일](workspace.md#11단계-글꼴-줄바꿈-설정-파일), [검색줄](workspace.md#12단계-검색줄), [언어와 앱 정보](workspace.md#13단계-언어-선택과-앱-정보), [여러 창](workspace.md#17단계-여러-창) |
| [SyncTeX로 PDF와 소스 사이 이동](synctex.md) | [조작](synctex.md#9-1-조작), [빌드 경로로 PDF 찾기](synctex.md#빌드-경로로-pdf-찾기), [줄을 찾는 방식](synctex.md#9-2-줄을-찾는-방식), [정확도](synctex.md#9-3-정확도) |
| [참조 복사](copy-reference.md) | [참조 형식](copy-reference.md#15-2-참조의-형식), [텍스트와 Markdown 줄 번호](copy-reference.md#15-4-텍스트와-markdown의-줄-번호), [PDF 위치](copy-reference.md#15-5-pdf의-위치), [소스 위치](copy-reference.md#15-6-pdf의-소스-위치), [diff 위치](copy-reference.md#15-7-diff의-위치) |

## 단축키로 찾기

| 입력 | 관련 동작 |
| --- | --- |
| `Ctrl+P` | [파일 이름이나 전체 경로로 찾기](files.md#8-3-이름이나-경로로-파일-찾기) |
| `Ctrl+F`, `F3` | [검색줄 열기와 검색 이어 가기](workspace.md#12단계-검색줄), [PDF 검색](documents.md#8-2-pdf-검색) |
| `F7`, `Shift+F7` | [다음 또는 이전 변경으로 이동](git.md#4단계-로컬-git-diff-보기) |
| `Ctrl`+클릭 | [PDF와 소스 사이 이동](synctex.md#9-1-조작) |
| `Ctrl+Shift+C` | 문서에서는 [선택한 내용의 참조 복사](copy-reference.md#15-1-조작), 파일 목록에서는 [절대 경로 복사](files.md#파일-메뉴와-단축키) |

단축키를 바꾸면 [단축키 안내](../../docs/keyboard-shortcuts.md)도 갱신합니다.
기능별 통과 기준과 실제 [검증 결과](../measurements.md#개발-단계별-기록)는
구분해서 기록합니다.
