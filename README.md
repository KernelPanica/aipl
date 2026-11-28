# AIPL — компилятор `aiplc`

C0 — компилятор языка AIPL на Rust 2021, без сторонних crates и без unsafe в собственном коде. C1 — независимый компилятор на AIPL в `compiler/`. Действующие правила языка — `SPECIFICATION.md`, модель SSA — `IR.md`. Поддерживаются строгие типы, вывод сигнатур функций, коллекции, варианты, циклы, модульные зависимости, value semantics с неизменяемыми параметрами, файловый ввод-вывод и трёхзначная проверка контрактов.

## Запуск

Требуется Rust/Cargo (проверено на 1.97.1).

```sh
cargo test
cargo run -- check examples/demo
cargo run -- build examples/demo && ./examples/demo/build/app        # 30
cargo run -- build examples/aipl-lexer && (cd examples/aipl-lexer && printf 'int x = 1\n' > source.aipl && ./build/app)
cargo run -- build examples/aipl-parser && (cd examples/aipl-parser && printf 'int x = 1 + 2 * 3\n' > source.aipl && ./build/app)
```

Команды: `check`, `ir`, `verify` (PROVEN/VIOLATED/UNKNOWN), `emit`, `build` (требует PROVEN всех контрактов). Коды выхода: 0 — успех, 1 — отклонение, 3 — ловушка исполнения.

## Компилятор на AIPL и bootstrap

Тесты `cargo test` собирают свежий C1 из исходников во временном каталоге; готовый `compiler/build/app` не используется как свидетельство. Для проверки конкретного поколения задайте `AIPL_C1_BIN=/absolute/path/to/app`.

```sh
cargo test --locked --offline
python3 -m unittest discover -s scripts -p 'test_*.py' -v
python3 scripts/bootstrap.py --output /tmp/aipl-bootstrap-run
```

Bootstrap требует подтверждённый PASS Stage 03 и новый выходной каталог вне исходного дерева. Он строит две чистые цепочки C0→C1→C2→C3, проверяет общий корпус и контракты, сравнивает канонический IR, Rust-код и бинарники. Хеши, версии инструментов, журналы и коды команд сохраняются в выходном каталоге. Подробности и доверенная база — `BOOTSTRAP.md`; фактические статусы — `reports/stage-03.md`, `reports/stage-04.md`. Самокомпиляция не доказывает корректность компилятора.

## Структура

- `src/lexer.rs` — лексер исходника (токены, позиции, отступы);
- `src/parser.rs` — парсер, загрузка проекта и манифестов, канонизация типов;
- `src/semantic.rs` — проверки, правила памяти, полнота match, вывод типов;
- `src/types.rs` — типы и унификация;
- `src/ir.rs`, `src/lower.rs`, `src/irvalidate.rs` — типизированный SSA, lowering и валидатор;
- `src/codegen_ir.rs`, `src/ireval.rs` — Rust backend и независимый IR-интерпретатор;
- `src/verify_ir.rs` — верификатор контрактов C0;
- `compiler/*.aipl` — исходники C1, включая собственные lowering, backend и верификатор;
- `scripts/bootstrap.py` — воспроизводимые изолированные сборки поколений;
- `src/main.rs` — CLI;
- `examples/demo` — демо Stage 0; `examples/aipl-lexer`, `examples/aipl-parser` — пробные программы на AIPL (доказательство самодостаточности языка);
- `stages/`, `reports/`, `docs/` — карточки, отчёты, дизайн и планы.

Отчёты и сохранённые свидетельства: `reports/`.
