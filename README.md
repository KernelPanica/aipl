# AIPL — компилятор `aiplc` (Stage 1)

Компилятор языка AIPL на Rust 2021, без сторонних crates и без unsafe. Реализован с чистого листа по карточкам `stages/STAGE-00.md` и `stages/STAGE-01.md`. Язык определён в `SPECIFICATION.md` (v0.2): типы (int, bool, string, byte, array, struct, variant, option, result), вывод типов функций, if/while/for/match, безопасная модель памяти (value semantics, неизменяемые параметры), файловый ввод-вывод в core, ловушки с кодом выхода 3, трёхзначный верификатор контрактов.

## Запуск

Требуется Rust/Cargo (проверено на 1.97.1).

```sh
cargo test
cargo run -- check examples/demo
cargo run -- build examples/demo && ./examples/demo/build/app        # 30
cargo run -- build examples/aipl-lexer && (cd examples/aipl-lexer && printf 'int x = 1\n' > source.aipl && ./build/app)
cargo run -- build examples/aipl-parser && (cd examples/aipl-parser && printf 'int x = 1 + 2 * 3\n' > source.aipl && ./build/app)
```

Команды: `check`, `verify` (PROVEN/VIOLATED/UNKNOWN), `emit`, `build` (требует PROVEN всех контрактов). Коды выхода: 0 — успех, 1 — отклонение, 3 — ловушка исполнения.

## Структура

- `src/lexer.rs` — лексер исходника (токены, позиции, отступы);
- `src/parser.rs` — парсер, загрузка проекта и манифестов, канонизация типов;
- `src/semantic.rs` — проверки, правила памяти, полнота match, вывод типов;
- `src/types.rs` — типы и унификация;
- `src/codegen.rs` — генерация безопасного Rust;
- `src/verify.rs` — верификатор контрактов;
- `src/main.rs` — CLI;
- `examples/demo` — демо Stage 0; `examples/aipl-lexer`, `examples/aipl-parser` — пробные программы на AIPL (доказательство самодостаточности языка);
- `stages/`, `reports/`, `docs/` — карточки, отчёты, дизайн и планы.

Отчёты: `reports/stage-00.md` (PASS), `reports/stage-01.md`.
