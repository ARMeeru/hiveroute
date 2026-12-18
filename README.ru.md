# HiveRoute (по-русски)

**Локальный оркестратор роя агентов-программистов.** HiveRoute (`hive`) разбивает цель на
граф задач (DAG), параллельно запускает агентов в изолированных git worktree и для каждой
задачи выбирает модель и effort по сложности, остаткам лимитов и накопленной статистике.

> Статус: **v0.1.0**. Честный список готового, измерений и пробелов — в
> [`docs/PROGRESS.md`](docs/PROGRESS.md).

![Рабочий стол HiveRoute](docs/ux/screenshots/workspace-ru-dark.png)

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

Требования: Rust 1.85+ (проверено на 1.99), Node 20+/pnpm 9+, `git`. Опционально: `codex` CLI
и зависимости Tauri.

```powershell
git clone https://github.com/endeprys/hiveroute.git
cd hiveroute
cargo build --release -p hive-cli

# интерактивное рабочее пространство (в стиле OpenCode): открыл и сразу работаешь
.\target\release\hive.exe

# офлайн-демо, провайдер не нужен
.\target\release\hive.exe run --provider fake "Исправить падающий тест"

# диагностика, провайдеры, оценка классификатора
.\target\release\hive.exe doctor
.\target\release\hive.exe providers
.\target\release\hive.exe eval

# реальные провайдеры (нужен их собственный официальный логин)
.\target\release\hive.exe run --provider codex "Добавить экспорт CSV с тестами"
.\target\release\hive.exe run --provider auto "Отрефакторить модуль парсера"

# рой: план и запуск
.\target\release\hive.exe swarm plan "Добавить экспорт CSV с тестами"
.\target\release\hive.exe swarm run --provider fake --ci "Добавить экспорт CSV с тестами"

# живой монитор лимитов (обновление каждые 30 секунд, полосы и обратный отсчёт)
.\target\release\hive.exe limits --watch --interval 30

# легаси-дашборд роя
.\target\release\hive.exe tui
.\target\release\hive.exe stats
.\target\release\hive.exe explain <turn-id>
```

Для людей CLI выглядит как полноценный терминальный интерфейс: скруглённые панели, цветные
бейджи статусов (256 цветов), полосы прогресса, спиннеры во время запросов к провайдерам и
обратный отсчёт до сброса лимитов. `hive limits` показывает здоровье каждого окна относительно
reserve/critical порогов, а `hive limits --watch --interval 30` обновляет экран и показывает
дельту (▲/▼) с прошлого замера. `hive stats`, `hive eval`, `hive swarm plan/run`, `hive doctor`
и `hive providers` оформлены в том же стиле. `NO_COLOR=1` или `HIVE_PLAIN=1` переключают вывод
в чистый ASCII (автоматически при перенаправлении в pipe/CI); `--json` не меняется.
`hive tui` — живой ratatui-дашборд с анимацией, прогресс-барами задач, шкалами лимитов и
вкладками агенты/лимиты/approvals/статистика.

Язык интерфейса: по умолчанию английский. `hive --lang ru` (или `HIVE_LANG=ru`) переключает
человекочитаемый вывод CLI и TUI на русский, а `[ui] language = "ru"` в `hive.toml` задаёт язык
постоянно. Приоритет: флаг > переменная окружения > конфиг. Вывод JSON, CSV и protocol не
переводится.

Выбор провайдера:

- `--provider auto` (по умолчанию) подключает всё доступное: Codex (если установлен и выполнен
  вход), записи `[providers.openai_compat]` из `hive.toml`, запущенные локальные endpoint'ы,
  OpenCode, Claude Code, Antigravity (`agy`), Grok Build через ACP (если установлен `grok`),
  настроенные `[providers.acp]` агенты и API-провайдеров, подключённых через
  `hive providers connect` (ключи в системном хранилище).
- `--provider fake` — детерминированный офлайн-провайдер для тестов и демо.
- `--provider codex`, `opencode`, `claude-code`, `antigravity`, `anthropic`, `opencode-api`,
  `gemini-api`, `openai-api`, `openrouter`, `local`, `openai-compat:<name>`, `local:<name>`,
  `acp:<name>` фиксируют одного провайдера.

### Интерактивное рабочее пространство (`hive`)

Запустите `hive` без подкоманды в терминале — откроется полноэкранное рабочее пространство в
стиле OpenCode, где всё под рукой, без отдельных команд:

- **Сразу чат и работа:** введите задачу в поле ввода и нажмите `Enter`. Ответ печатается
  потоково, решения роутера объясняют выбранных провайдера/модель/effort, результаты проверок,
  согласования и ошибки показываются прямо в ленте. Следующие сообщения продолжают ту же сессию.
- **Всё через `/`-команды** (палитра с фильтрацией открывается при вводе `/`):
  `/help`, `/model [auto|<provider> <model>]` (выбор моделей из runtime-каталога), `/providers`
  (или `/connect`) — каталог провайдеров и подключение режимов CLI/API, `/sessions` и `/new`
  (возобновить или начать сессию), `/mode [cost|balanced|quality]`,
  `/effort [low|medium|high|auto]`, `/limits`, `/status`, `/update [check|install]`, `/suggest`,
  `/init`, `/clear`, `/quit`.
- **Согласования и отмена:** запрос согласования показывается с деталями риска и политики
  (`a` разрешить, `s` разрешить для сессии, `d` отклонить, `c` отменить). Во время выполнения
  статус-бар анимируется, `Esc` / `Ctrl+C` отменяют ход.
- **Клавиши и редактирование:** `Enter` отправить, `Ctrl+J` перенос строки, стрелки/Home/End/
  Backspace/Delete, `Ctrl+U`/`Ctrl+W`, история ввода — Up/Down, прокрутка ленты — `PgUp`/`PgDn`,
  `Ctrl+B` — боковая панель (маршрут, сессия, провайдеры, лимиты). На узком терминале панель
  скрывается автоматически.
- **Подключение провайдеров внутри TUI:** `/providers` показывает реальный каталог с режимами
  CLI-логина и API; при выборе API-режима ключ вводится в маскированном поле и сохраняется только
  в системном хранилище (`x` — отключить). Для CLI-режима показывается команда официального входа
  и подсказка по установке.
- Если stdin/stdout не TTY (pipe, CI), `hive` без аргументов печатает справку и завершается, а не
  зависает. `hive tui` остаётся легаси-дашбордом роя.

### Провайдеры, идеи и обновления с GitHub

- `hive providers catalog [--json]` показывает актуальный список агентов и API с режимами
  «CLI/подписка» и «API»: Codex, Claude, OpenCode, Antigravity, OpenRouter, локальные endpoint'ы,
  Grok Build (ACP), а также пошаговые записи для Kiro, Pi, Muse Code, fx и ACP Registry (GitHub
  Copilot, Devin, Cline, Amp, Factory Droid и др.). Полный список и источники —
  [docs/PROVIDERS.md](docs/PROVIDERS.md).
- `hive providers connect <id> --mode cli` проверяет установленный CLI и показывает команду
  официального входа; `--mode api --key-stdin` сохраняет API-ключ в системном хранилище (не в
  argv и не в конфиге). `hive providers disconnect` удаляет ключ.
- `hive providers models [--provider <id>] [--json]` показывает рабочий пул моделей провайдера с
  effort, контекстом, поддержкой tools/vision, классом стоимости и состоянием;
  `hive providers model <provider> <model> enable|disable [--json]` включает или отключает
  модель. Отключённые модели не показываются в `/model` и исключаются из авто-маршрутизации,
  явных пинов и fallback (настройки хранятся в SQLite).
- `hive suggest [--open] [--json]` печатает или открывает форму идей на GitHub.
- `hive update --check [--json]` проверяет GitHub Releases; `hive update --install [--json]`
  скачивает архив для платформы, сверяет `SHA256SUMS.txt` и заменяет бинарник.
- Десктоп использует реальное ядро (`hive ui snapshot --json`, doctor и каталог провайдеров) без
  демо-данных; подключение провайдеров и проверка обновлений доступны в Настройках.

У Claude Code нет команды списка моделей, поэтому для автоматического каталога задайте
`HIVE_CLAUDE_MODELS` (id через запятую). Antigravity берёт модели из `agy models` (или
`HIVE_ANTIGRAVITY_MODELS`); для ACP-агентов аналогично `HIVE_ACP_MODELS`.

### Десктоп (Tauri 2 + Svelte 5)

```powershell
cd apps\desktop
pnpm install
pnpm dev                  # превью в браузере на mock-bridge
pnpm test                 # 55 тестов Vitest + axe
pnpm run check            # svelte-check
pnpm build                # статическая сборка фронтенда
pnpm tauri dev            # нативное окно (нужны зависимости Tauri)
pnpm tauri build          # установщики (в v0.1.0 не собирались в CI)
```

Провайдеры подключаются на вкладке **«Провайдеры»** в верхней навигации десктопа (она же есть
в «Настройках» и в мастере настройки). Для каждого провайдера/режима есть панель **пула
моделей**: список рабочих моделей, фильтр и включение/отключение по одной или все сразу (те же
настройки, что и в CLI). У OpenCode там два режима: **OpenCode CLI** показывает
команды `npm install -g @opencode/cli` и `opencode auth login`, а кнопка «Подключить» проверяет
установленный CLI; **OpenCode inference API** запрашивает API-ключ в маскированном поле и хранит
его в системном хранилище ОС. Браузерное превью (`pnpm dev`) не запускает локальное ядро и
показывает подсказку вместо каталога — используйте `pnpm tauri dev` (или `hive` / `hive tui`).
Соберите CLI (`cargo build -p hive-cli`) или задайте `HIVE_BIN`: Tauri-оболочка сначала ищет
`target/debug/hive.exe` (или `target/release/hive.exe`) в репозитории, затем `hive` в PATH.

Tauri-оболочка предоставляет webview только узкие команды (`hive_cli`, подключение/отключение
провайдеров, `hive_open_url`), которые запускают локальный бинарник `hive`. Плагины shell/fs/network
не выданы; CSP ограничен self/IPC/loopback.

Интерфейс десктопа открывается в **светлой** теме (тёмная и системная остаются доступны,
сохранённые настройки в приоритете) с увеличенным масштабом шрифта. В режиме `pnpm tauri dev`
Vite игнорирует Rust-каталог `src-tauri`, поэтому пересборка на Windows больше не блокирует
dev-сервер (EBUSY).

Скриншоты (тёмная/светлая тема, EN/RU, ширина 390px, ошибка входа, пустая доска, статистика,
диагностика, настройки) лежат в [`docs/ux/screenshots/`](docs/ux/screenshots/), кликабельные
макеты — в [`docs/ux/index.html`](docs/ux/index.html).

## Что вошло в v0.1.0

- **Роутер:** чистая детерминированная политика по tier/возможностям; давление лимитов из
  окон 300/10080 минут; мягкий резерв (потолок required tier = low и двойной весовой
  коэффициент стоимости); флаг критического лимита и fallback; жёсткий стоп; гистерезис;
  ограниченное исследование с seed; полный trace.
- **Классификатор:** правила + 68 размеченных задач и 9 ловушек; опциональный локальный
  LLM-классификатор с таймаутом и проверкой JSON; `hive eval`.
- **Провайдеры:** Codex App Server (официальный логин, явные model/effort в каждом ходе,
  approvals, лимиты); OpenCode CLI; Claude Code CLI; ACP-клиент по stdio; OpenAI-совместимый и
  локальный HTTP-провайдер с SSE; fake; обнаружение (включая WSL).
- **Ядро:** SQLite WAL + FTS5, миграции только дописыванием (v1–v4, включая настройки моделей
  провайдеров), рой (DAG, заявки, worktree, очередь слияния, доска, resume/stop), верификация и
  откат, очередь, replay, статистика, hooks, реестр MCP, абстракция хранилища ключей, резервная
  копия чужих неотслеживаемых файлов, loopback WebSocket (handshake/auth).
- **Безопасность:** политики команд/сети, контроль путей, поиск и маскирование секретов,
  обёртка недоверенного контента, оценка риска approvals, хэш-цепочка аудита.
- **Repo-index:** приоритет инструкций (`.hive/instructions.md` > `AGENTS.md` > `CLAUDE.md`),
  упоминания `@file`/`@folder`/`@git`/`@url`/`@thread`, инкрементальная карта репозитория,
  память проекта.
- **CLI/TUI:** `run`, `doctor`, `providers`, `limits`, `stats`, `eval`, `explain`, `queue`,
  `replay`, `thread`, `attach`, `swarm`, `config`, `mcp`, `protocol`, `completions`, `tui`;
  JSON/CI режимы; коды выхода 0–4; TUI на ratatui.
- **Десктоп:** Svelte 5 workspace (карточки/DAG/список/таймлайн), композер с планом и оценкой,
  инспектор, статистика, решения роутера с trace, диагностика, настройки, мастер первого
  запуска, палитра команд, горячие клавиши, пустые/ошибочные состояния, EN/RU,
  светлая/тёмная/системная тема (светлая по умолчанию), вкладка «Провайдеры» с подключениями и
  пулом моделей, увеличенный масштаб шрифта.

Подробности и известные пробелы (агентный tool-loop для «сырых» OpenAI-совместимых endpoint'ов,
выбор профиля Codex, бенчмарк/DND локальных моделей, живые тесты Codex и установщик Tauri,
fuzz/mutation) — в [`docs/PROGRESS.md`](docs/PROGRESS.md).

## Важно

- HiveRoute **не обходит лимиты и не нарушает ToS** провайдеров.
- HiveRoute **не читает и не копирует** учётные данные Codex/ChatGPT: используется только
  официальный `codex login`.
- Ключи API хранятся только в системном хранилище (Windows Credential Manager / Keychain /
  libsecret).

## Лицензия

MIT © HiveRoute contributors. См. [LICENSE](LICENSE) и [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
