# HiveRoute (по-русски)

**Локальный оркестратор роя агентов-программистов.** HiveRoute (`hive`) разбивает цель на
граф задач (DAG), параллельно запускает агентов в изолированных git worktree и для каждой
задачи выбирает модель и effort по сложности, остаткам лимитов и накопленной статистике.

> Статус: v0.1.0 в активной разработке. Честный список готового и пробелов — в
> [`docs/PROGRESS.md`](docs/PROGRESS.md).

## Что умеет

- Экономит лимиты подписки ChatGPT Plus через официальный логин `codex` и `codex app-server`
  (без оплаты API).
- Объединяет провайдеров: Codex, OpenCode, Claude Code, ACP-агенты, локальные модели
  (Ollama/LM Studio/llama.cpp) и OpenAI-совместимые API как запасные.
- Рой агентов: роли planner, coder, reviewer, tester, explorer, integrator, doc-writer; DAG,
  заявки на файлы, общая доска заметок, очередь слияния.
- Объяснимые решения роутера: для каждого хода сохраняется причина, оценка стоимости и
  альтернативы; исходы и реальные дельты лимитов влияют на статистику.
- Локальность и приватность: SQLite на вашем ПК, ключи только в системном хранилище, без
  телеметрии и без сети, кроме выбранных вами провайдеров.

## Быстрый старт

```powershell
cargo build --release -p hive-cli
cargo run -p hive-cli -- doctor
cargo run -p hive-cli -- eval
cargo run -p hive-cli -- run --provider fake "Исправить падающий тест"
cargo run -p hive-cli -- swarm plan "Добавить экспорт CSV с тестами"
```

Интерфейс: `hive` (CLI/TUI) и `apps/desktop` (Tauri 2 + Svelte). Подробности — в `docs/`.

## Важно

- HiveRoute **не обходит лимиты и не нарушает ToS** провайдеров.
- HiveRoute **не читает и не копирует** учётные данные Codex/ChatGPT: используется только
  официальный `codex login`.
- Ключи API хранятся только в системном хранилище (Windows Credential Manager / Keychain /
  libsecret).

## Лицензия

MIT © HiveRoute contributors. См. [LICENSE](LICENSE) и [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
