# Rust + Axum для опытного Rails-разработчика

Это практический разбор Rust и библиотек, которые используются в этом проекте. Примеры взяты из реального кода репозитория, поэтому документ одновременно служит введением в язык и картой кодовой базы.

Документ можно читать последовательно. Если Rust уже знаком, разделы про Axum, SQLx, Cargo и устройство проекта удобно использовать как справочник.

## 1. Главное отличие от Rails

Rails — большой фреймворк с соглашениями: модель наследуется от `ApplicationRecord`, контроллер — от `ApplicationController`, связи между файлами и классами во многом выводятся из их имён.

Rust — компилируемый язык со статической типизацией, проверкой владения памятью и минимальным runtime. Axum — HTTP-фреймворк и система маршрутов, а не аналог всего Rails. Остальные возможности подключаются отдельными пакетами, которые в Rust называются **crates**:

| Задача | В Rails | В этом проекте |
|---|---|---|
| HTTP и маршруты | Rails Router, controllers | Axum, `src/http` |
| Асинхронный runtime | Puma, concurrent-ruby, Sidekiq | Tokio |
| Модели и SQL | Active Record | SQLx, структуры и функции репозиториев |
| Миграции | Active Record migrations | SQLx migrations, SQL-файлы |
| Зависимости | `Gemfile`, Bundler | `Cargo.toml`, `Cargo.lock`, Cargo |
| Запуск команд | `rake`, `rails` | `make`, `cargo run`, `cargo build` |
| Конфигурация | `credentials`, `ENV`, dotenv | переменные окружения, `.env`, `src/configuration.rs` |
| HTML | ERB | Tera |
| Сессии | Rails session cookies | `tower-cookies` |
| Логи | Rails Logger | `tracing`, `tracing-subscriber` |
| Очередь сообщений | Sidekiq, Sneakers | RabbitMQ через Lapin |
| PDF | Prawn и другие gems | `genpdf` |

В Rust связи видны прямо в коде: `main` загружает конфигурацию, подключает PostgreSQL и RabbitMQ, а `AppState::new` собирает зависимости HTTP-приложения. Автозагрузки классов, метаклассов и Rails callbacks здесь нет.

Точка входа HTTP-сервера — [`src/bin/server.rs`](../src/bin/server.rs):

```rust
#[tokio::main]
async fn main() -> Result<()> {
    let configuration = Configuration::load()?;
    logging::initialize(&configuration);
    let pool = database::connect(&configuration.database_url).await?;
    let publisher = Arc::new(TaskPublisher::new(configuration.amqp_url.clone()).await?);
    http::run(configuration, pool, publisher).await
}
```

Уже в этом небольшом фрагменте видны важные свойства Rust:

- тип результата и ошибки объединён в `Result`;
- оператор `?` досрочно возвращает ошибку;
- асинхронные операции завершаются через `.await`;
- `Arc` разделяет publisher между частями приложения;
- `#[tokio::main]` запускает асинхронный runtime.

## 2. Базовый синтаксис Rust

### Переменные и изменяемость

```rust
let title = "Разобраться в Rust";
let mut count = 1;
count += 1;
```

`let` объявляет переменную. По умолчанию она неизменяема; `mut` разрешает присваивание и изменение:

```rust
let mut tasks = Vec::new();
tasks.push(task);
```

Это не означает, что каждый объект глубоко заморожен. Изменяемость относится к конкретной привязке и заимствованию, а правила ссылок подробнее разобраны ниже.

Тип обычно выводится, но его можно указать явно:

```rust
let port: u16 = 8080;
let database_url: String = String::from("postgres://localhost/rust");
```

Тип после объявления не меняется:

```rust
let count = 1;
// count = "two"; // ошибка компиляции
```

Rust разрешает **shadowing** — объявить новую переменную с тем же именем:

```rust
let email = input.email;
let email = email.trim().to_owned();
```

Во второй строке создаётся новая привязка `email`. Это не изменение типа старой переменной: теперь у нас новый `String`, а исходное значение больше не доступно под этим именем.

### Константы

```rust
const ACCESS_LIFETIME_MINUTES: i64 = 15;
const MAX_IMAGE_SIZE: usize = 5 * 1024 * 1024;
```

Тип константы указывается явно. Значение вычисляется на этапе компиляции.

Существует также `static` для глобальных значений с фиксированным временем жизни, но изменяемое глобальное состояние в приложении лучше не размещать. Зависимости этого проекта хранятся в `AppState`.

### `if`, `else` и выражения

```rust
if task.done {
    status = "Выполнена";
} else {
    status = "Ожидает агента";
}
```

Скобки вокруг условия не нужны, фигурные скобки обязательны. Условие должно иметь тип `bool`: пустая строка, `0` и `None` не преобразуются в `false` автоматически.

`if` — выражение и может возвращать значение:

```rust
let notice = if id == 0 { "created" } else { "updated" };
```

Обе ветки должны вернуть совместимые типы.

Вариант `if let` удобен для извлечения значения:

```rust
if let Some(user_id) = session.user_id {
    // user_id имеет тип i64
}
```

### `match` вместо сложного `case`

```rust
match task.priority {
    TaskPriority::High => "high",
    TaskPriority::Medium => "medium",
    TaskPriority::Low => "low",
}
```

`match` проверяет полноту разбора: если добавить новый вариант enum и забыть обработать его, компилятор сообщит об ошибке. Это сильнее обычного Ruby `case`, потому что отсутствие подходящей ветки не остаётся незамеченным на этапе компиляции.

Сопоставление может содержать условие:

```rust
match value.parse::<i64>() {
    Ok(id) if id > 0 => id,
    _ => return Err(json_error(StatusCode::BAD_REQUEST, "invalid id")),
}
```

`Ok(id)` — pattern matching: если результат успешен, значение извлекается в `id`. Символ `_` означает любой оставшийся случай.

### Циклы

```rust
for attribute in attributes {
    // перебор значений коллекции
}

for index in 0..10 {
    // 0, 1, ..., 9
}

loop {
    // бесконечный цикл; выход через break, return или ошибку
}
```

`0..10` — диапазон без правой границы, `0..=10` — включая 10. `while` тоже существует:

```rust
while let Some(delivery) = consumer.next().await {
    // обработать delivery
}
```

На практике для коллекций часто удобнее итераторы: `map`, `filter`, `collect`.

### Модули и видимость

Файл [`src/lib.rs`](../src/lib.rs) объявляет модули библиотеки:

```rust
pub mod agents;
pub mod auth;
pub mod configuration;
pub mod database;
pub mod http;
pub mod messaging;
pub mod models;
pub mod queues;
pub mod tasks;
pub mod users;
```

`mod agents;` подключает `src/agents.rs` или `src/agents/mod.rs`. Отдельные файлы одного модуля можно объявлять внутри `mod`, как сделано в `src/http/mod.rs`.

Импортируются элементы через пространства имён:

```rust
use crate::{
    agents,
    models::{Agent, AgentRole},
};
```

- `crate` — корень текущего crate;
- `super` — родительский модуль;
- `std` — стандартная библиотека;
- `sqlx::PgPool` — тип из внешнего crate;
- `{Agent, AgentRole}` — несколько элементов одного пути.

По умолчанию элементы приватны для текущего модуля и его потомков. `pub` делает их доступными снаружи, `pub(crate)` ограничивает видимость текущим crate.

Неиспользуемые импорты обычно вызывают предупреждение компилятора. В этом проекте `cargo clippy -- -D warnings` превращает предупреждения в ошибки.

### Исполняемые файлы и библиотека

`src/lib.rs` собирает библиотеку `rust_task_queue`. Файлы из `src/bin` используют её как внешний crate:

```rust
use rust_task_queue::{configuration::Configuration, database, logging};
```

Так три бинарника разделяют одну реализацию:

- `server`;
- `database`;
- `pdf-generator`.

## 3. Владение и заимствование: главная новая тема после Ruby

В Ruby объекты разделяются ссылками, а память освобождает сборщик мусора. В Rust сборщика мусора нет. Компилятор проверяет правила владения и автоматически вызывает освобождение ресурса в конце области видимости.

### Владение и move

```rust
let first = String::from("task");
let second = first;
```

`String` владеет выделенной в куче памятью. Присваивание **перемещает** владение из `first` в `second`; после этого `first` использовать нельзя:

```rust
// println!("{first}"); // ошибка: value borrowed here after move
println!("{second}");
```

Это называется **move semantics**. Move не создаёт глубокую копию содержимого строки.

Простые типы вроде `i64`, `bool` и `char` реализуют `Copy`, поэтому копируются:

```rust
let first: i64 = 42;
let second = first;
println!("{first} {second}");
```

`Copy` подходит только для типов, которые можно безопасно скопировать побитово. `String`, `Vec` и `Task` так не работают.

### `clone`

Если нужна независимая копия, её запрашивают явно:

```rust
let original = String::from("description");
let copy = original.clone();
```

В проекте `Task`, `User` и `Agent` реализуют `Clone`. Не стоит вызывать `clone()` автоматически при каждой ошибке borrow checker: иногда правильнее передать ссылку или изменить владение.

### Заимствование через `&`

```rust
fn print_task(task: &Task) {
    println!("{}", task.title);
}

let task = Task { /* поля */ };
print_task(&task);
println!("{}", task.title); // task всё ещё доступен
```

`&Task` — разделяемая ссылка. Функция заимствует значение на время вызова, но не забирает владение.

В реальных сигнатурах это встречается постоянно:

```rust
pub async fn by_email(pool: &PgPool, email: &str) -> Result<User, UserError>
```

Функция не владеет пулом или строкой email. Она лишь использует их во время выполнения.

### Изменяемая ссылка `&mut`

```rust
fn complete(task: &mut Task) {
    task.done = true;
}
```

Одновременно может существовать либо одна `&mut` ссылка, либо любое число `&` ссылок, но не и то и другое вместе. Компилятор исключает целый класс data races ещё до запуска программы.

В транзакциях SQLx виден похожий подход:

```rust
let mut transaction = self.pool.begin().await?;
sqlx::query("DELETE FROM task_tags WHERE task_id = $1")
    .bind(task.id)
    .execute(&mut *transaction)
    .await?;
```

`transaction` изменяется, поэтому передаётся изменяемая ссылка. Запись `&mut *transaction` разыменовывает владельца и снова заимствует саму транзакцию; это идиоматично для executor SQLx.

### Время жизни и `Drop`

Когда владелец выходит из области видимости, Rust вызывает `drop`. Файлы, соединения и другие ресурсы закрываются через реализацию `Drop`, без обязательного `ensure`.

Транзакция SQLx, удалённая без `commit`, откатывается при освобождении. Поэтому ранний `return Err(...)` не оставляет частично применённую операцию:

```rust
let mut transaction = self.pool.begin().await?;
// запросы...
transaction.commit().await?;
```

Если до `commit` произойдёт `?`, транзакция будет удалена и откатится.

### Символ `&` — не блок Ruby

В Ruby `&object` может быть связано с передачей блока. В Rust:

```rust
&task        // разделяемая ссылка
&mut task    // изменяемая ссылка
```

А `*` в выражении разыменовывает ссылку:

```rust
let value = *reference;
```

В типе `&Task` символ `&` обозначает не владение, а заимствование. Здесь нет ручного `free` и обычной арифметики указателей как в C.

## 4. Основные типы Rust

| Категория | Примеры | Что важно |
|---|---|---|
| Логический | `bool` | Только `true` и `false` |
| Целые со знаком | `i8`, `i16`, `i32`, `i64`, `isize` | ID PostgreSQL здесь — `i64` |
| Целые без знака | `u8`, `u16`, `u32`, `u64`, `usize` | Размеры и индексы часто — `usize` |
| Числа с плавающей точкой | `f32`, `f64` | Не используются для точных денежных значений |
| Символ Unicode | `char` | Кодовая точка Unicode, 32 бита |
| Строковый срез | `&str` | Заимствованное представление UTF-8 |
| Владеющая строка | `String` | Изменяемая строка в куче |
| Массив | `[i64; 3]` | Фиксированная длина — часть типа |
| Срез | `&[Task]`, `&mut [Task]` | Заимствованная последовательность |
| Вектор | `Vec<Task>` | Владеющий динамический массив |
| Кортеж | `(i64, String)` | Несколько значений разных типов |
| Структура | `Task`, `AppState` | Именованные поля |
| Enum | `TaskPriority`, `Result`, `Option` | Один из нескольких вариантов |
| Функция/замыкание | `fn`, `Fn`, `FnMut`, `FnOnce` | Поведение как значение |
| Trait object | `dyn Error` | Динамический полиморфизм |

Неявных числовых преобразований нет:

```rust
let count: i32 = 3;
let id: i64 = i64::from(count);
```

Часто используется `as`, но для потенциально сужающих преобразований лучше проверяемые `TryFrom`:

```rust
let timestamp = now.timestamp() as usize;
```

В проекте timestamps заведомо положительны, поэтому такое преобразование допустимо.

### `String` и `&str`

Это две разные, очень частые формы строк:

```rust
let borrowed: &str = "title";
let owned: String = borrowed.to_owned();
let again: &str = &owned;
```

- литерал `"title"` имеет тип `&'static str`;
- `String` владеет байтами и может их изменять;
- `&str` заимствует UTF-8 без владения;
- `to_owned`, `to_string`, `format!` создают `String`;
- `.trim()` обычно возвращает `&str` внутри исходной строки.

В проекте часто делают:

```rust
let email = input.email.trim().to_owned();
```

Сначала пробелы удаляются как срез, затем создаётся владеющая строка, которая переживёт `input`.

Строки содержат UTF-8. Метод `.len()` возвращает число **байтов**, а не пользовательских символов. Для перебора кодовых точек используют `.chars()`.

## 5. Структуры, enum и атрибуты

### Структуры

Модель из [`src/models.rs`](../src/models.rs):

```rust
#[derive(Clone, Debug, FromRow, Serialize)]
pub struct User {
    pub id: i64,
    pub email: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub created_at: DateTime<Utc>,
}
```

Структура похожа на объект с фиксированными полями, но сама по себе не является Active Record и не содержит поведения сохранения.

Создание:

```rust
let session = SessionData {
    user_id: Some(user.id),
    agent_id: None,
};
```

Обновление на основе другого значения:

```rust
let updated = Task {
    title: new_title,
    ..existing
};
```

Синтаксис `..existing` заполняет оставшиеся поля и при необходимости перемещает их.

### `#[derive(...)]`

`#[derive]` генерирует реализации стандартных или внешних traits на этапе компиляции:

- `Clone` — метод `.clone()`;
- `Debug` — форматирование через `{:?}`;
- `Serialize` и `Deserialize` — Serde;
- `FromRow` — преобразование строки SQLx в структуру;
- `sqlx::Type` — отображение enum на тип PostgreSQL;
- `Error` из thiserror — ошибка и её `Display`.

Это не runtime monkey patching: код генерируется компилятором и проверяется типами.

### Атрибуты Serde

```rust
#[serde(skip_serializing)]
pub password_hash: String,

#[serde(flatten)]
pub task: Task,

#[serde(rename = "uid", skip_serializing_if = "Option::is_none")]
pub user_id: Option<i64>,
```

- `skip_serializing` не выводит секрет в JSON;
- `flatten` помещает поля вложенной структуры на текущий уровень;
- `rename` меняет имя поля в JSON;
- `skip_serializing_if` убирает отсутствующее значение;
- `rename_all = "lowercase"` преобразует варианты enum в строки вроде `"high"`.

Атрибуты Serde отвечают за сериализацию, **не за валидацию**. Email и длина пароля проверяются через crate `validator` и обработчики.

### Enum

В отличие от Ruby-символа, enum имеет конечный набор вариантов:

```rust
pub enum TaskPriority {
    Low,
    Medium,
    High,
}
```

SQLx и Serde получают правила отображения:

```rust
#[sqlx(type_name = "task_priority", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
```

Enum может хранить данные:

```rust
pub enum TaskError {
    NotFound,
    NoTasks,
    ImageTooLarge,
    Database(sqlx::Error),
}
```

Это не набор констант, а алгебраический тип: значение находится ровно в одном варианте.

### Кортежные структуры

В HTTP-слое есть небольшие типы-обёртки:

```rust
pub(crate) struct UserSession(pub i64);
pub(crate) struct AuthenticatedUser(pub i64);
```

Они отличают обычный `i64` от идентификатора, уже прошедшего проверку. Это пример **newtype pattern**: тип сам сообщает, откуда значение взялось.

## 6. Методы, `self`, `&self` и `&mut self`

Методы объявляются в блоке `impl`:

```rust
impl TaskService {
    pub async fn get(&self, user_id: i64, id: i64) -> Result<Task, TaskError> {
        // ...
    }
}
```

Вызов:

```rust
let task = state.tasks.get(user_id, id).await?;
```

Примерное соответствие Ruby:

```ruby
state.tasks.get(user_id, id)
```

Но Rust заранее знает тип receiver и не ищет метод динамически.

### Формы `self`

```rust
impl Example {
    fn read(&self) { /* заимствует */ }
    fn change(&mut self) { /* изменяет */ }
    fn consume(self) { /* забирает владение */ }
    fn new() -> Self { Self { /* ... */ } }
}
```

- `&self` — чтение и операции без изменения владельца;
- `&mut self` — изменение;
- `self` — потребление значения, например финальная сборка объекта;
- отсутствие `self` — associated function, аналог классового метода `Example::new()`.

В проекте `TaskPublisher::new` — associated function, а `publish_task_created(&self)` — метод. `AuthService::new` создаёт сервис, `issue_user_access(&self)` выпускает JWT.

Rust не поддерживает перегрузку методов и аргументы по умолчанию. Для разных сценариев создают отдельные имена или входную структуру, например `TaskInput`.

## 7. `Option`: отсутствие значения без `nil`

В Rust нет `nil`. Для отсутствующего значения используется:

```rust
pub enum Option<T> {
    Some(T),
    None,
}
```

Пример из модели задачи:

```rust
pub struct Task {
    pub image_url: Option<String>,
    pub assigned_agent_id: Option<i64>,
    pub assigned_at: Option<DateTime<Utc>>,
}
```

- `None` — SQL `NULL` или отсутствие значения;
- `Some(String::new())` — строка существует, но пуста;
- `Some(0)` — число существует и равно нулю.

### Извлечение значения

```rust
if let Some(agent_id) = task.assigned_agent_id {
    println!("{agent_id}");
}
```

Вариант `let-else` удобен для раннего выхода:

```rust
let Some(updated) = updated else {
    return Err(TaskError::NotFound);
};
```

После `else` `updated` имеет тип `Task`, а не `Option<Task>`.

### Методы `Option`

```rust
let status = task.image_url.as_deref().unwrap_or("—");
let user_id = session.user_id.ok_or_else(|| redirect("/login"))?;
```

Полезные операции:

| Метод | Что делает |
|---|---|
| `is_some`, `is_none` | Проверяет наличие |
| `unwrap_or(default)` | Возвращает значение или default |
| `unwrap_or_else(function)` | Вычисляет default только при `None` |
| `map(function)` | Преобразует содержимое `Some` |
| `and_then(function)` | Цепочка, которая сама возвращает `Option` |
| `as_ref`, `as_deref` | Заимствует содержимое |
| `ok_or`, `ok_or_else` | Превращает `Option` в `Result` |

`unwrap()` и `expect()` вызывают panic при `None`. Их используют только при доказанном инварианте или в примерах, а не как замену обработки пользовательского ввода.

`Option<&String>` и `Option<&str>` не дублируют строку. Метод `as_deref()` особенно удобен при удалении файла по URL:

```rust
self.images.remove(existing.image_url.as_deref()).await;
```

## 8. Векторы, HashMap и итераторы

### `Vec<T>`

```rust
let mut attributes = Vec::new();
attributes.push(attribute);
```

`Vec<T>` — владеющий динамический массив. В проекте списки моделей возвращаются как `Vec<Task>`, `Vec<Agent>`, `Vec<TagDetails>`.

Доступ:

```rust
let first = &tasks[0]; // panic при выходе за границы
let first = tasks.get(0); // Option<&Task>
```

`get` безопаснее, если индекс пришёл извне.

`&[T]` — заимствованный срез:

```rust
fn unique_ids(ids: &[i64]) -> Vec<i64>
```

Функция читает любую последовательность элементов без владения исходным `Vec`.

### `HashMap<K, V>`

```rust
let mut attributes_by_tag: HashMap<i64, Vec<TagAttribute>> = HashMap::new();
attributes_by_tag.entry(attribute.tag_id).or_default().push(attribute);
```

Это типизированный аналог Ruby Hash. Метод `entry(...).or_default()` получает изменяемую ссылку на существующий вектор или создаёт пустой.

В отличие от Ruby Hash:

- типы ключа и значения фиксированы;
- нет гарантированного порядка перебора;
- доступ и изменение подчиняются правилам заимствования;
- безопасный параллельный доступ требует синхронизации.

В проекте `HashMap<i64, String>` используется для PDF URL, а `HashMap<String, String>` — для атрибутов тега в форме.

### Итераторы

```rust
let items = tasks
    .into_iter()
    .map(|task| TaskPageItem {
        pdf_url: pdf_urls.remove(&task.id),
        task,
    })
    .collect::<Vec<_>>();
```

- `into_iter()` потребляет коллекцию и выдаёт владеющие элементы;
- `iter()` заимствует элементы через `&T`;
- `iter_mut()` выдаёт `&mut T`;
- `map` преобразует;
- `filter` отбирает;
- `collect` собирает результат в нужный тип.

Пример фильтрации с сохранением уникальности:

```rust
ids.iter()
    .copied()
    .filter(|id| *id > 0 && seen.insert(*id))
    .collect()
```

`copied()` превращает итератор `&i64` в `i64`. Внутри `filter` `id` — ссылка на элемент, поэтому читается `*id`.

Итераторы ленивы: промежуточный `Vec` после каждого `map` не создаётся.

## 9. `Result` и обработка ошибок

Вместо исключений ожидаемые сбои возвращаются:

```rust
pub enum Result<T, E> {
    Ok(T),
    Err(E),
}
```

Типичная сигнатура:

```rust
pub async fn by_id(pool: &PgPool, id: i64) -> Result<User, UserError>
```

Обработка:

```rust
match users::by_id(&state.pool, user_id).await {
    Ok(user) => Json(user).into_response(),
    Err(_) => json_error(StatusCode::NOT_FOUND, "user not found"),
}
```

### Оператор `?`

Вместо многословной проверки:

```rust
let pool = database::connect(&configuration.database_url).await?;
```

`?` делает примерно следующее:

1. при `Ok(value)` извлекает `value`;
2. при `Err(error)` досрочно возвращает ошибку из текущей функции;
3. при необходимости преобразует её через `From`/`Into` к типу ошибки функции.

Поэтому `main -> Result<()>` может использовать `anyhow::Error`, а доменные функции — конкретные `UserError`, `TaskError`, `QueueError`.

### Ошибки предметной области через thiserror

Из [`src/users.rs`](../src/users.rs):

```rust
#[derive(Debug, Error)]
pub enum UserError {
    #[error("user not found")]
    NotFound,
    #[error("email already registered")]
    EmailTaken,
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Password(#[from] bcrypt::BcryptError),
}
```

`#[from]` автоматически создаёт преобразование исходной ошибки, поэтому `?` после SQLx работает без ручного `.map_err`.

Нарушение уникальности PostgreSQL превращается в доменную ошибку:

```rust
if error
    .as_database_error()
    .and_then(|database_error| database_error.code())
    .is_some_and(|code| code == "23505")
{
    UserError::EmailTaken
} else {
    UserError::Database(error)
}
```

HTTP-слой сопоставляет `EmailTaken` с 409, а не пытается сам разбирать ошибку драйвера.

### `anyhow` на границах приложения

В бинарниках и инфраструктуре используется `anyhow::Result`:

```rust
async fn main() -> Result<()> {
    let configuration = Configuration::load()?;
    // ...
    Ok(())
}
```

`anyhow::Context` добавляет полезный контекст:

```rust
PgConnection::connect(&url)
    .await
    .context("connect to maintenance database")?;
```

Общее правило:

- библиотека и доменная логика — конкретные enums через thiserror;
- `main`, CLI и места, где важна цепочка разных инфраструктурных ошибок, — anyhow.

### Panic

`panic!`, `unwrap()` и `expect()` не являются заменой `Result` для ожидаемых ситуаций. Panic означает нарушение инварианта или непредусмотренный сбой.

HTTP-сервер использует `CatchPanicLayer`: клиент получает 500, panic логируется. Это защитный барьер, а не способ управления обычным сценарием.

## 10. Traits, generics и lifetimes

### Traits вместо модулей с методами и duck typing

Trait задаёт поведение:

```rust
trait ImageStore {
    async fn save(&self, image: &TaskImage) -> Result<String, TaskError>;
}
```

Конкретный тип реализует его:

```rust
impl ImageStore for FileImageStore {
    async fn save(&self, image: &TaskImage) -> Result<String, TaskError> {
        // ...
    }
}
```

В текущем проекте многие зависимости конкретны, но traits активно применяются самими библиотеками:

- `Serialize` и `Deserialize`;
- `FromRow`;
- `IntoResponse`;
- `FromRequestParts`;
- `std::error::Error`;
- `Display`, `FromStr`, `From`;
- `Future`.

`impl FromStr for TaskPriority` позволяет писать:

```rust
let priority = "high".parse::<TaskPriority>()?;
```

Это не наследование: `TaskPriority` не является подклассом `FromStr`.

### Generics

```rust
fn first<T>(values: &[T]) -> Option<&T> {
    values.first()
}
```

`T` подставляется на этапе компиляции, обычно без динамической диспетчеризации. Это **мономорфизация**: компилятор создаёт конкретные реализации для используемых типов.

Пример из проекта:

```rust
fn parse_variable<T>(name: &str, fallback: T) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    // ...
}
```

Функция работает и для `u16`, и для других типов, реализующих `FromStr`. Связанный тип `T::Err` тоже получает ограничения.

### `impl Trait` и `dyn Trait`

- `impl Trait` — конкретный тип, скрытый сигнатурой, статическая диспетчеризация;
- `dyn Trait` — trait object, динамическая диспетчеризация через vtable.

`IntoResponse` в Axum позволяет возвращать разные типы ответов, пока они реализуют нужный trait. В проекте handlers обычно возвращают уже готовый `Response`, чтобы ветки `Json`, redirect и ошибка имели один тип.

### Lifetimes

Время жизни — это не количество секунд работы программы, а область, в которой ссылка доказуемо валидна:

```rust
fn longest<'a>(left: &'a str, right: &'a str) -> &'a str {
    if left.len() >= right.len() { left } else { right }
}
```

`'a` сообщает, что результат живёт не дольше исходных ссылок. Владения при этом не происходит.

В проекте встречается:

```rust
Transaction<'_, Postgres>
```

`'_` просит компилятор вывести конкретное время жизни. Транзакция связана с соединением и не должна пережить его.

Часто lifetimes выводятся автоматически, поэтому обычные `&Task` и `&str` не требуют явных обозначений.

### `'static`

`'static` означает, что значение может существовать всю программу. Строковые литералы имеют такой тип. Он не означает «глобальная переменная» и не всегда требует утечки памяти: владеющие `String`, `Vec` и `Task` тоже могут удовлетворять `'static`, потому что не содержат коротких заимствований.

## 11. `Box`, `Arc`, `Mutex` и разделяемое состояние

### `Box<T>`

`Box` владеет значением в куче:

```rust
let error: Box<dyn std::error::Error> = Box::new(error);
```

Он полезен для рекурсивных типов, больших значений и trait objects. Обычные модели проекта в `Box` не нуждаются.

### `Arc<T>`

`Arc` — атомарный reference-counted указатель для разделения владения между потоками:

```rust
let publisher = Arc::new(TaskPublisher::new(url).await?);
let state = AppState::new(configuration, pool, publisher)?;
```

`Arc::clone(&publisher)` создаёт новую ссылку на тот же объект, а не глубокую копию. Внутренний publisher освобождается после исчезновения последней ссылки.

Для одного потока существует `Rc`, но асинхронное приложение с несколькими задачами использует потокобезопасный `Arc`.

### `Mutex<T>`

`Arc` разделяет владение, но не делает внутреннее изменение автоматически безопасным. Поэтому publisher содержит:

```rust
resources: Mutex<Option<PublisherResources>>
```

В проекте это `tokio::sync::Mutex`, потому что соединение удерживается между `.await`:

```rust
let mut resources = self.resources.lock().await;
```

`std::sync::Mutex` блокирует поток ОС и обычно не подходит для удержания guard через `.await`. `tokio::sync::Mutex` предназначен для асинхронных задач.

Правило `Arc<Mutex<T>>` не следует применять бездумно: SQL pool, HTTP state и каналы часто предоставляют собственную синхронизацию.

## 12. Асинхронность: `async`, `.await` и Tokio

В Ruby/Rails фоновую работу часто выполняют threads или отдельные процессы. В Rust асинхронная функция создаёт `Future`:

```rust
async fn load_user() -> Result<User, UserError> {
    // ...
}
```

Вызов без `.await` только создаёт future и не выполняет её до конца:

```rust
let user = load_user().await?;
```

### Tokio runtime

Атрибут:

```rust
#[tokio::main]
async fn main() -> Result<()> {
```

создаёт runtime, внутри которого выполняется `main`. Axum, SQLx и Lapin используют этот же runtime.

Асинхронность особенно полезна при ожидании сети: HTTP-запросы, PostgreSQL и RabbitMQ не блокируют отдельный поток на каждое соединение.

### `tokio::select!`

```rust
tokio::select! {
    () = cancellation.cancelled() => return Ok(()),
    delivery = consumer.next() => {
        // обработать следующее сообщение
    }
}
```

`select!` ждёт несколько асинхронных операций и выполняет ветку первой завершившейся. Так PDF-consumer одновременно ждёт сообщения и сигнал остановки.

### `spawn` и `spawn_blocking`

`tokio::spawn` запускает асинхронную задачу:

```rust
tokio::spawn(async move {
    shutdown_signal().await;
    shutdown.cancel();
});
```

`move` перемещает захваченные значения внутрь замыкания. Без него задача могла бы ссылаться на локальные переменные, которые исчезнут раньше завершения.

Блокирующую работу лучше выносить в `spawn_blocking`:

```rust
tokio::task::spawn_blocking(move || write_pdf(&output_task, &directory, &output_filename))
    .await??;
```

Генерация PDF синхронна и использует CPU. Если выполнять её прямо в async handler, она может задерживать другие задачи runtime.

Два `?` здесь нужны для двух уровней результата:

1. ошибка JoinHandle — задача не завершилась нормально;
2. ошибка самой генерации PDF.

### Таймауты и отмена

```rust
tokio::time::timeout(Duration::from_secs(30), generator.generate(task_id)).await
```

Таймаут ограничивает ожидание. `CancellationToken` из `tokio-util` передаёт намерение остановиться в reconnect loop и consumer.

Асинхронность не отменяет обычные правила: SQL остаётся последовательным там, где важна транзакция, а общее изменяемое состояние защищается синхронизацией.

## 13. Axum: состояние, маршруты, handlers и extractors

### `AppState` — контейнер зависимостей

В [`src/http/mod.rs`](../src/http/mod.rs):

```rust
pub struct AppState {
    pub configuration: Configuration,
    pub pool: PgPool,
    pub tasks: TaskService,
    pub queues: QueueService,
    pub auth: AuthService,
    pub templates: Tera,
    pub session_key: tower_cookies::Key,
}
```

`AppState::new` собирает зависимости и возвращает `Arc<AppState>`. Это ручной dependency injection без глобального Service Locator.

`PgPool`, `Tera` и сервисы разделяются между запросами; request-specific данные в `AppState` не записываются.

### Маршруты

```rust
Router::new()
    .route("/", get(pages::home))
    .route("/login", get(auth_handlers::login_page).post(auth_handlers::login_submit))
    .route("/api/tasks/{id}", get(task_handlers::api_get))
```

В Axum 0.8 параметр пути записывается `{id}`, а не `:id`.

`Router` объединяет handlers и layers. `nest_service` подключает статические файлы:

```rust
.nest_service("/static", ServeDir::new("web/static"))
.nest_service("/uploads", ServeDir::new(upload_directory))
```

### Handler и extractors

```rust
pub async fn api_me(
    State(state): State<Arc<AppState>>,
    AuthenticatedUser(user_id): AuthenticatedUser,
) -> Response {
    // ...
}
```

- `State` извлекает общее состояние;
- `AuthenticatedUser` — собственный extractor, проверяющий JWT;
- `Path<String>` читает параметр;
- `Query<HashMap<String, String>>` читает query string;
- `Json<T>` разбирает JSON;
- `Form<T>` — URL-encoded форму;
- `Multipart` — файлы и поля multipart;
- `Request` даёт доступ ко всему HTTP-запросу.

Extractor, читающий тело (`Json`, `Form`, `Multipart`, `Request`), должен быть последним аргументом. Остальные extractors работают с частями запроса.

### `IntoResponse`

```rust
Json(user).into_response()
StatusCode::NO_CONTENT.into_response()
Redirect::to("/tasks").into_response()
```

`IntoResponse` превращает результат в HTTP response. В проекте есть helpers:

```rust
fn json_error(status: StatusCode, message: &str) -> Response
fn redirect(location: &str) -> Response
fn render(state: &AppState, template: &str, status: StatusCode, context: &Context) -> Response
```

Так обработчики не повторяют формирование ошибок и HTML.

### Собственный extractor аутентификации

Упрощённая идея `AuthenticatedUser`:

```rust
impl FromRequestParts<Arc<AppState>> for AuthenticatedUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let claims = authenticate_bearer(parts, state)?;
        claims
            .user_id
            .map(Self)
            .ok_or_else(|| json_error(StatusCode::UNAUTHORIZED, "invalid or expired token"))
    }
}
```

Если extractor возвращает ошибку, handler не вызывается. Это ближе к `before_action :authenticate_user!`, но проверка типизирована: у handler без `AuthenticatedUser` просто не будет user ID.

Для браузерных страниц используются `UserSession`, `AgentSession` и `AdminSession`. Они читают подписанную cookie и перенаправляют на login или возвращают 403.

### Layers и middleware

```rust
.layer(DefaultBodyLimit::max(MAX_IMAGE_SIZE + 1024 * 1024))
.layer(CookieManagerLayer::new())
.layer(middleware::from_fn(log_requests))
.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
.layer(CatchPanicLayer::custom(handle_panic))
```

Layer оборачивает сервис. Важно помнить, что порядок добавления влияет на порядок выполнения: каждый новый layer находится снаружи предыдущих.

Собственный request logger получает `Next`:

```rust
async fn log_requests(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    // залогировать статус и длительность
    response
}
```

`/health` специально пропускается, чтобы health checks не засоряли логи.

### Tera и HTML

Tera похожа на Jinja2 и поддерживает наследование:

```html
{% extends "base.html" %}
{% block content %}
  <h1>{{ title }}</h1>
{% endblock %}
```

Данные собираются явно:

```rust
let mut context = base_context("Задачи");
context.insert("tasks", &items);
context.insert("wide", &true);
render(&state, "tasks.html", StatusCode::OK, &context)
```

Tera экранирует HTML по расширению шаблона. Макросы вызываются с именованными аргументами:

```html
{{ macros::error(message=error) }}
```

Шаблоны и CSS читаются относительно рабочей директории. Собранный бинарник не включает их автоматически; Dockerfile копирует `web/` рядом с приложением.

## 14. SQLx вместо Active Record

### Пул соединений

`PgPool` — пул соединений PostgreSQL. Он создаётся один раз и клонируется как дешёвая ссылка на общий пул:

```rust
let pool = database::connect(&configuration.database_url).await?;
```

В `PgPoolOptions` заданы максимум соединений и timeout получения соединения. Не нужно создавать новый пул на каждый запрос.

### Запросы

```rust
sqlx::query_as::<_, User>(
    "SELECT id, email, password_hash, created_at FROM users WHERE id = $1",
)
.bind(id)
.fetch_optional(pool)
.await?
.ok_or(UserError::NotFound)
```

- `query_as::<_, User>` использует `FromRow` для преобразования строки;
- `$1` — параметр PostgreSQL;
- `.bind(id)` связывает значение, а не вставляет его строкой в SQL;
- `fetch_optional` возвращает `Option<User>`;
- `fetch_one` ожидает ровно одну строку;
- `fetch_all` возвращает `Vec<T>`;
- `execute` подходит для запросов без модели результата.

SQLx также умеет compile-time checked macros `query!` и `query_as!`, проверяющие запрос по схеме. В этом проекте используются динамические `query`/`query_as`, чтобы сборка не требовала запущенной базы или подготовленного offline-каталога. Типы моделей и bind-параметры всё равно проверяются Rust, а SQL выполняется PostgreSQL.

### Нет магии Active Record

Структура `Task` не имеет `save`, `destroy`, associations и callbacks:

- изменение поля не отправляет SQL;
- связи не подгружаются лениво;
- запросы видны в `users.rs`, `tasks.rs`, `agents.rs`, `queues.rs`;
- ошибки драйвера преобразуются в доменные явно;
- список полей выбирается запросом, а не из соглашения фреймворка.

Это ближе к репозиториям и явным query objects, чем к `Task.find(...).update(...)`.

### Транзакции

```rust
let mut transaction = self.pool.begin().await?;
let created = sqlx::query_as::<_, Task>(/* ... */)
    // binds
    .fetch_one(&mut *transaction)
    .await?;
synchronize_routing(&mut transaction, &created).await?;
transaction.commit().await?;
```

Все запросы внутри атомарной операции получают `&mut *transaction`. Если случайно выполнить часть через `self.pool`, она выйдет за пределы транзакции.

Без `commit` Drop откатывает транзакцию. После создания задачи отдельно публикуется событие RabbitMQ: сама публикация не входит в PostgreSQL-транзакцию.

### SQL-миграции

Файлы находятся в `migrations/`:

```text
0001_init.sql
0002_agents_and_queues.sql
0003_queue_management.sql
0004_rename_tag_attribute_code.sql
0005_task_pdfs.sql
```

Применение:

```rust
sqlx::migrate!("./migrations").run(pool).await?;
```

SQLx хранит применённые версии в `_sqlx_migrations`. Повторный `make db-migrate` безопасен.

В отличие от Goose-файлов Go-версии, здесь только up-миграции. Для пересоздания локальной базы есть `make db-reset`.

База по умолчанию называется `rust`, чтобы не пересекаться с базой `golang` исходного проекта. Имя меняется через `DB_NAME`.

## 15. Аутентификация и подписанные сессии

### Пароли

Пароли хешируются bcrypt:

```rust
let password_hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
let valid = bcrypt::verify(password, &user.password_hash).unwrap_or(false);
```

В БД сохраняется только hash. `password_hash` исключён из JSON через Serde.

### Access JWT

`AuthService` выпускает HS256 JWT со сроком 15 минут и issuer `golang`, сохранённым для совместимости с Go-версией. Claims содержат:

- `uid` для пользователя или `aid` для агента;
- `principal` — `user` или `agent`;
- `exp`, `iat`, `iss`.

`jsonwebtoken::Validation` проверяет алгоритм, подпись, срок и issuer. Неверный тип principal не даёт доступа к чужой группе маршрутов.

### Refresh tokens

Refresh token — случайные 32 байта в hex, а не JWT. Он хранится в таблице и живёт семь дней.

Ротация происходит в транзакции:

1. старый непросроченный token удаляется с `RETURNING user_id`/`agent_id`;
2. создаётся новый token;
3. транзакция фиксируется.

Повторное использование старого token даёт 401. Logout удаляет token и делает отзыв немедленным.

### Подписанная cookie

`SessionData` содержит два независимых идентификатора:

```rust
struct SessionData {
    user_id: Option<i64>,
    agent_id: Option<i64>,
}
```

Значение сериализуется в JSON и подписывается `tower-cookies`. Ключ вычисляется из `SESSION_SECRET` через SHA-512. Cookie имеет:

- имя `golang`;
- `HttpOnly`;
- `SameSite=Lax`;
- путь `/`;
- срок семь дней.

Подпись защищает от изменения, но **не шифрует** содержимое. Секреты в такую cookie помещать нельзя.

## 16. RabbitMQ и PDF в отдельном процессе

### Publisher

`TaskPublisher` подключается через Lapin, объявляет:

- durable direct exchange `tasks`;
- durable queue `task.pdf.generation`;
- binding по ключу `task.created`.

После создания задачи отправляется JSON:

```json
{"task_id": 42}
```

Publisher включает `confirm_select`, использует persistent delivery и ждёт подтверждение broker. При ошибке выполняется повторное подключение и вторая попытка.

Lapin требует стандартный RabbitMQ vhost `/` в форме `%2f`. Конфигурация проекта нормализует `amqp://guest:guest@localhost:5672/` автоматически, поэтому исходный URL из Go-версии продолжает работать.

### Consumer

Отдельный бинарник [`src/bin/pdf-generator.rs`](../src/bin/pdf-generator.rs) создаёт тот же pool, generator и `CancellationToken`.

Consumer:

- ограничивает prefetch одним сообщением;
- подтверждает корректно обработанное сообщение через `ack`;
- отбрасывает невалидное сообщение;
- для отсутствующей задачи делает `ack`, не создавая бесконечный retry;
- при временной ошибке делает `nack(requeue = true)`;
- переподключается после обрыва с задержкой;
- ограничивает генерацию 30 секундами.

Это аналог отдельного queue worker вроде Sidekiq/Sneakers, но топология AMQP и подтверждения видны прямо в коде.

### PDF

`genpdf` создаёт A4 PDF со встроенным DejaVu Sans, поэтому русские поля не зависят от шрифтов операционной системы.

Сначала документ пишется во временный файл в целевой директории, затем атомарно сохраняется как `task-<ID>.pdf`. Только после этого в `task_pdfs` записывается URL `/uploads/task-<ID>.pdf`.

Синхронная генерация вызывается через `spawn_blocking`, чтобы не блокировать Tokio worker.

## 17. Cargo, crate и зависимости

### Crate и package

**Crate** — единица компиляции Rust: библиотека или бинарник. **Package** содержит `Cargo.toml` и может собирать несколько crates. Этот package собирает библиотеку и три бинарника.

Начало [`Cargo.toml`](../Cargo.toml):

```toml
[package]
name = "rust-task-queue"
version = "0.1.0"
edition = "2024"
rust-version = "1.94"
```

- `name` — имя package;
- `edition` — редакция языка с совместимыми группами возможностей;
- `rust-version` — минимальная версия компилятора;
- `Cargo.lock` фиксирует точные версии всего дерева зависимостей.

Бинарники объявлены явно:

```toml
[[bin]]
name = "server"
path = "src/bin/server.rs"
```

### Зависимости и features

```toml
axum = { version = "0.8", features = ["macros", "multipart"] }
sqlx = { version = "0.9", default-features = false, features = [
  "runtime-tokio",
  "tls-rustls",
  "postgres",
  "chrono",
  "migrate",
  "macros"
] }
tower-cookies = { version = "0.11", features = ["signed"] }
```

Версии используют семантическое версионирование Cargo. `Cargo.lock` коммитится, а `--locked` запрещает его автоматическое обновление во время воспроизводимой сборки.

Features включают только нужные возможности. Например, `default-features = false` уменьшает лишние компоненты SQLx, а `signed` включает подпись cookies.

### Основные команды

```bash
cargo run --bin server             # собрать и запустить HTTP-сервер
cargo run --bin pdf-generator      # запустить worker
cargo run --bin database -- setup  # передать setup бинарнику database
cargo build --bins                 # debug-сборка всех бинарников
cargo build --release --locked     # оптимизированная воспроизводимая сборка
cargo check --all-targets          # быстрая проверка типов без финального кода
cargo fmt --all                    # форматирование через rustfmt
cargo fmt --check                  # только проверить форматирование
cargo clippy --all-targets -- -D warnings
cargo test --all-targets --locked
cargo fetch --locked               # скачать зависимости по lockfile
cargo tree                         # показать дерево зависимостей
```

`--` отделяет аргументы Cargo от аргументов запускаемой программы. Поэтому в `cargo run --bin database -- setup` слово `setup` получает CLI `database`, а не Cargo.

`cargo check` быстро проверяет типы. `cargo build` создаёт бинарники. `cargo run` делает и то, и другое, затем запускает выбранный бинарник.

`rustfmt` стандартизирует форматирование. Clippy ищет ошибки и неидиоматичные конструкции; `-D warnings` повышает предупреждения до ошибок.

### Профиль release

```toml
[profile.release]
lto = "thin"
codegen-units = 1
strip = true
```

Здесь включены link-time optimization, одна codegen unit и удаление символов. Это уменьшает итоговый артефакт, но увеличивает время сборки. Во время разработки обычно используют debug profile.

## 18. Makefile для привычных команд

`Makefile` — файл задач системной утилиты `make`. Он не является частью Rust и играет здесь роль коротких команд, похожих на `rails db:*` и `rake`.

```make
run:
	cargo run --bin server
```

- `run` — target;
- следующая строка — shell recipe;
- перед командой нужен **символ табуляции**;
- `make run` запускает рецепт.

Команды объявляются phony:

```make
.PHONY: run build check db-setup db-reset
```

Тогда наличие файла с таким именем не мешает запуску.

Переменные:

```make
TAILWINDCSS_VERSION := 4.3.5
TAILWINDCSS := bin/tailwindcss
```

`:=` относится к make, а не Rust. Значение подставляется как `$(TAILWINDCSS)`.

Зависимость целей:

```make
css: $(TAILWINDCSS)
	$(TAILWINDCSS) -i ./web/static/input.css -o ./web/static/style.css --minify
```

Перед сборкой CSS make скачает standalone Tailwind CLI, если его ещё нет. `$@` в рецепте означает имя текущей цели.

### Команды проекта

| Команда | Что делает | Аналог Rails |
|---|---|---|
| `make run` | `cargo run --bin server` | `rails server` |
| `make run-pdf-generator` | запускает queue worker | отдельный Sidekiq/Sneakers process |
| `make build` | release-сборка и копирование в `bin/` | подготовка артефакта |
| `make check` | rustfmt + Clippy | RuboCop и проверка стиля |
| `make css` | собирает Tailwind CSS | сборка assets |
| `make css-watch` | watcher CSS | assets watcher |
| `make db-create` | создаёт БД | `rails db:create` |
| `make db-migrate` | применяет миграции | `rails db:migrate` |
| `make db-seed` | заполняет начальные данные | `rails db:seed` |
| `make db-setup` | create + migrate + seed | `rails db:setup` |
| `make db-drop` | удаляет БД | `rails db:drop` |
| `make db-reset` | пересоздаёт и заполняет БД | `rails db:reset` |

## 19. Как устроен этот проект

```text
src/
  bin/
    server.rs           HTTP-процесс
    database.rs         CLI для БД
    pdf-generator.rs    RabbitMQ worker
  lib.rs                модули общей библиотеки
  configuration.rs      .env и конфигурация
  logging.rs            tracing и формат логов
  models.rs             модели, enums, Serde и SQLx-отображения
  users.rs              регистрация и пользователи
  agents.rs             агенты и роли
  tasks.rs              задачи, изображения и транзакции
  queues.rs             очереди, теги и маршрутизация
  auth.rs               JWT и refresh tokens
  database.rs           pool, миграции, create/drop, seeds
  messaging.rs          RabbitMQ publisher и consumer
  pdf_generator.rs      генерация PDF
  http/
    mod.rs              AppState, Router, sessions, extractors, middleware
    pages.rs            главная страница
    auth_handlers.rs    пользовательская аутентификация
    task_handlers.rs    задачи и multipart
    agents.rs           кабинет и API агента
    admin.rs            администрирование
migrations/             SQLx-миграции
web/
  templates/            Tera-шаблоны
  static/               Tailwind CSS
Cargo.toml              package и зависимости
Cargo.lock              зафиксированные версии
Makefile                команды разработки
Dockerfile              multi-stage release image
compose.yaml            PostgreSQL, RabbitMQ, server и worker
```

Путь REST-запроса:

```text
main
  → AppState::new
  → Router
  → AuthenticatedUser / другой extractor
  → handler
  → TaskService / QueueService / функции репозитория
  → SQLx
  → PostgreSQL
  → Json(...).into_response()
```

Путь задачи после создания:

```text
handler
  → TaskService.create
  → PostgreSQL transaction
  → TaskPublisher.publish_task_created
  → RabbitMQ exchange tasks
  → queue task.pdf.generation
  → PdfGenerator.generate
  → task-<ID>.pdf и task_pdfs
```

Для браузерных страниц вместо JWT extractor используется session extractor, а ответ рендерится через Tera.

## 20. Частые ловушки после Ruby/Rails

1. **Неизменяемость по умолчанию.** Для изменения переменной нужен `mut`.
2. **Присваивание может переместить значение.** После move старое имя нельзя использовать; нужна ссылка или `clone`.
3. **Нет `nil` и truthiness.** Проверяют `Option::None`, `Result::Err`, пустоту и числовые значения явно.
4. **Ошибка не всплывёт сама.** Её обрабатывают через `match`, `if let` или возвращают через `?`.
5. **`String` и `&str` — разные типы.** Один владеет памятью, другой заимствует содержимое.
6. **Нет неявных числовых преобразований.** `i32`, `i64`, `u64` и `usize` различаются.
7. **Нельзя держать произвольные ссылки «на всякий случай».** Borrow checker требует, чтобы источник жил достаточно долго.
8. **`clone()` не является универсальным решением.** Иногда он создаёт лишнюю работу; сначала стоит проверить, можно ли заимствовать значение.
9. **Структура не сохраняется в БД сама.** Нужен явный SQL-запрос через SQLx.
10. **Serde не валидирует ввод.** Сериализация и validation — отдельные concerns.
11. **`unwrap()` не заменяет обработку ошибок.** Он вызывает panic при `Err` или `None`.
12. **`Arc` не синхронизирует изменение.** Для общего изменяемого состояния нужна подходящая синхронизация.
13. **`std::sync::Mutex` не стоит удерживать через `.await`.** В асинхронном случае используют Tokio mutex или перестраивают код.
14. **Блокирующая CPU/IO работа мешает Tokio.** Её выносят в `spawn_blocking`.
15. **Нет наследования и monkey patching.** Используют композицию, traits и generics.
16. **`match` должен быть полным.** Это помогает при расширении enums.
17. **Iterator не выполняет работу без потребителя.** Нужен `collect`, `for`, `sum` или другой terminal operation.
18. **Рабочая директория важна.** `web/templates`, `web/static` и `.env` читаются относительно неё.
19. **`Cargo.lock` нужно коммитить.** Для воспроизводимой сборки используют `--locked`.
20. **Не вся ошибка равна 500.** `NotFound`, `EmailTaken`, ошибки валидации и JWT переводятся в подходящие HTTP-статусы.

## 21. Минимальный словарь синтаксиса

| Запись | Значение |
|---|---|
| `let value = expression` | объявить неизменяемую переменную |
| `let mut value = expression` | объявить изменяемую переменную |
| `&Type` | разделяемая ссылка |
| `&mut Type` | изменяемая ссылка |
| `*reference` | разыменование |
| `Some(value)` / `None` | наличие/отсутствие значения `Option` |
| `Ok(value)` / `Err(error)` | успех/ошибка `Result` |
| `value?` | извлечь успех или вернуть ошибку |
| `Vec<Type>` | динамический массив |
| `&[Type]` | заимствованный срез |
| `HashMap<K, V>` | типизированная хеш-таблица |
| `Type::function()` | associated function или элемент пространства имён |
| `value.method()` | вызов метода |
| `Type { field: value }` | литерал структуры |
| `Enum::Variant` | вариант enum |
| `match value { ... }` | сопоставление с образцом |
| `if let Some(x) = option` | извлечение `Some` |
| `let Some(x) = option else { ... };` | извлечение с ранним выходом |
| `|argument| expression` | замыкание |
| `move || ...` | замыкание, забирающее захваченные значения |
| `async fn` | функция, возвращающая Future |
| `future.await` | ожидание Future |
| `tokio::spawn(async move { ... })` | новая асинхронная задача |
| `Arc<T>` | потокобезопасное разделяемое владение |
| `Box<dyn Trait>` | владеющий trait object |
| `impl Trait for Type` | реализация поведения |
| `fn function<T>(value: T)` | обобщённая функция |
| `'a` | имя времени жизни ссылки |
| `'_` | выведенное время жизни |
| `#[derive(...)]` | генерация реализаций traits |
| `#[serde(...)]` | настройка Serde |
| `#[sqlx(...)]` | настройка отображения SQLx |
| `..Default::default()` | заполнить остальные поля значениями по умолчанию |
| `_` | игнорировать значение или вариант pattern |

## 22. Что читать в коде дальше

Хороший порядок по реальным файлам:

1. [`src/bin/server.rs`](../src/bin/server.rs) — `main`, `Result`, `?`, `Arc`, `.await`.
2. [`src/configuration.rs`](../src/configuration.rs) — structs, associated functions, `String`, `Url`, обработка окружения.
3. [`src/models.rs`](../src/models.rs) — structs, enums, derives, Serde и SQLx types.
4. [`src/users.rs`](../src/users.rs) — `Result`, доменные ошибки, SQLx и простые async-функции.
5. [`src/auth.rs`](../src/auth.rs) — claims, JWT, транзакции и refresh rotation.
6. [`src/tasks.rs`](../src/tasks.rs) — владение, `Option`, `Vec`, файлы, транзакции и TaskService.
7. [`src/queues.rs`](../src/queues.rs) — `HashMap`, `HashSet`, итераторы, grouping и транзакции.
8. [`src/http/mod.rs`](../src/http/mod.rs) — `AppState`, Router, layers, session и собственные extractors.
9. [`src/http/auth_handlers.rs`](../src/http/auth_handlers.rs) — handlers, JSON, forms, cookies и HTTP-ошибки.
10. [`src/http/task_handlers.rs`](../src/http/task_handlers.rs) — JSON, multipart, urlencoded и преобразование входных данных.
11. [`src/messaging.rs`](../src/messaging.rs) — `Arc<Mutex<_>>`, Lapin, reconnect и `tokio::select!`.
12. [`src/pdf_generator.rs`](../src/pdf_generator.rs) — `spawn_blocking`, временные файлы и PDF.
13. [`src/bin/database.rs`](../src/bin/database.rs) и [`src/database.rs`](../src/database.rs) — CLI, миграции и seeds.
14. [`Cargo.toml`](../Cargo.toml) и [`Makefile`](../Makefile) — зависимости и автоматизация.

После этих файлов основные конструкции остального приложения уже не должны выглядеть незнакомо.
