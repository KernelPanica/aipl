# AIPL — компилятор `aiplc` (Stage 0)

Минимальный проверенный компилятор языка AIPL на Rust 2021, без сторонних crates и без unsafe. Реализован с чистого листа по карточке `stages/STAGE-00.md` (прототип aipl-bootstrap не использовался). Язык определён в `SPECIFICATION.md`.

## Запуск

Требуется Rust/Cargo (проверено на 1.97.1).

```sh
cargo test
cargo run -- check examples/demo
cargo run -- verify examples/demo
cargo run -- emit examples/demo
cargo run -- build examples/demo
./examples/demo/build/app    # вывод: 30
```

`check` — синтаксические и семантические проверки. `verify` — трёхзначная верификация контрактов: `PROVEN` (структурное равенство после символической подстановки), `VIOLATED` (звучный контрпример), `UNKNOWN` (вне фрагмента доказательства). `emit` — печать сгенерированного Rust-кода. `build` — требует PROVEN всех контрактов, пишет `build/generated.rs` и вызывает rustc. Коды выхода: `0` — успех, `1` — отклонение/ошибка.

## Структура

- `src/ast.rs` — AST и модель проекта;
- `src/lexer.rs` — лексер выражений;
- `src/parser.rs` — парсер выражений/операторов, загрузка проекта и манифестов;
- `src/semantic.rs` — области видимости, доступ к модулям и зависимостям, валидация контрактов;
- `src/verify.rs` — верификатор PROVEN/VIOLATED/UNKNOWN;
- `src/codegen.rs` — генерация безопасного Rust;
- `src/main.rs` — CLI;
- `tests/integration.rs` — отрицательные и end-to-end тесты;
- `examples/demo` — демопроект (вывод `30`);
- `stages/` — карточки этапов; `reports/` — отчёты; `docs/` — дизайн и планы.

Дальнейшие этапы — по карточкам `stages/STAGE-01.md` … `stages/STAGE-05.md`. Отчёт о Stage 0: `reports/stage-00.md`.
