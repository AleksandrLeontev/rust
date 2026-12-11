# Rust Task Queue

Порт учебного проекта `golang` на Rust. Сохранены HTML-интерфейс, REST API, JWT access/refresh tokens, подписанные сессии, PostgreSQL, RabbitMQ, очереди задач и отдельный PDF-generator.

## Стек

- **Axum + Tokio + Tower** — HTTP-сервер, middleware и статические файлы;
- **SQLx** — асинхронный PostgreSQL и миграции;
- **Tera** — server-side HTML-шаблоны;
- **tower-cookies** — подписанные сессионные cookies;
- **jsonwebtoken + bcrypt** — JWT и хеширование паролей;
- **Lapin** — RabbitMQ publisher и consumer;
- **genpdf** — Unicode PDF со встроенным шрифтом DejaVu Sans;
- **tracing** — текстовые логи в debug и JSON в release;
- **Tailwind CSS** — интерфейс, собранный CSS уже находится в репозитории.

## Быстрый старт

Нужны Rust 1.94+, PostgreSQL и RabbitMQ:

```bash
cp .env.example .env   # при необходимости измени DB_* и AMQP_URL
make db-setup          # создать базу, применить миграции и сиды
make run               # http://localhost:8080
make run-pdf-generator # в отдельном терминале
```

Доступы после setup:

- пользователь: `demo@example.com` / `password123`;
- агент и администратор: `agent@example.com` / `password123`;
- администратор Queue System: `admin@example.com` / `password123`.

Кабинет агента: http://localhost:8080/agent/login. Управление очередями, тегами и агентами находится в `/agent/admin`.

## Docker Compose

```bash
docker compose up --build
```

Compose запускает PostgreSQL, RabbitMQ, выполняет setup базы и поднимает HTTP-сервер с PDF-generator. Приложение доступно на http://localhost:8080, панель RabbitMQ — на http://localhost:15672 (`guest` / `guest`).

Остановка: `docker compose down`. Команда `docker compose down -v` также удалит базу, очереди и загруженные файлы.

## Задачи и очереди

Пользователь создаёт задачи с описанием, приоритетом `low`, `medium` или `high` и изображением JPEG/PNG/GIF до 5 МБ. Теги сопоставляются со всеми выбранными атрибутами задачи. Связи `queue_tags` и `queue_agents` определяют, какой агент может получить задачу.

`Get task` атомарно назначает свободную задачу из очередей агента: сначала `high`, затем `medium` и `low`, внутри приоритета — по времени создания. Конкурентные агенты не получают одну задачу благодаря `FOR UPDATE SKIP LOCKED`.

После создания задачи сервер публикует событие `task.created` в RabbitMQ. PDF-generator сохраняет `task-<ID>.pdf` и записывает ссылку в `task_pdfs`.

## Команды

| Make | Cargo |
|---|---|
| `make run` | `cargo run --bin server` |
| `make run-pdf-generator` | `cargo run --bin pdf-generator` |
| `make build` | `cargo build --release` |
| `make check` | `cargo fmt --check` и `cargo clippy` |
| `make db-create` | `cargo run --bin database -- create` |
| `make db-migrate` | `cargo run --bin database -- migrate` |
| `make db-seed` | `cargo run --bin database -- seed` |
| `make db-setup` | `cargo run --bin database -- setup` |
| `make db-drop` | `cargo run --bin database -- drop` |
| `make db-reset` | `cargo run --bin database -- reset` |

По умолчанию используется база `rust`, чтобы локальная Rust-версия не пересекалась с базой исходного Go-проекта. Имя можно изменить через `DB_NAME`.

## Структура

- `src/bin/server.rs` — HTTP-сервер;
- `src/bin/pdf-generator.rs` — RabbitMQ consumer;
- `src/bin/database.rs` — CLI управления базой;
- `src/http/` — маршруты, handlers, sessions и JWT extractors;
- `src/{users,agents,tasks,queues}.rs` — репозитории и бизнес-логика;
- `src/messaging.rs` — AMQP-топология, publisher confirms и reconnect;
- `migrations/` — SQLx-миграции;
- `web/` — Tera-шаблоны и Tailwind CSS.

## Tailwind CSS

Для обычного запуска CLI не нужен. После изменения стилей:

```bash
make css
make css-watch
```

Makefile скачивает standalone Tailwind CLI в игнорируемую папку `bin/`; Node.js не требуется.
