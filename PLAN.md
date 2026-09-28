# Rathole alpha → надёжный транспорт: анализ и план работ

> Статус: **этапы A, B и E1 реализованы** (см. раздел 11 «Состояние реализации»). D, C1 и E2–E8 остаются.
> Область: `src/network/chat/*`, `src/application*`, `src/domain/relay.rs`, `src/tui/*`, тесты и документация.
> Разбор и чистка фичевых веток выполнены — см. §13 и единый список беклога в §11.

---

## 0. Метод и достоверность

Что сделано:

- прочитан весь Rust-код (`src/`, ~13 000 строк), `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/*`, `openspec/specs/*`, архив изменений `openspec/changes/archive/*`, `Justfile`, `AGENTS.md`;
- факты о транспорте проверены **по исходникам iroh 1.0.3** в cargo-реестре (`~/.cargo/registry/src/.../iroh-1.0.3`, `iroh-relay-1.0.3`, `iroh-base-1.0.3`) — цитаты с `файл:строка` ниже;
- использована официальная документация iroh и материалы по QUIC-паттернам (ссылки в разделе 5).

Чего **не** сделано: приложение не запускалось, реальный двухмашинный сценарий не воспроизводился. Все выводы — статические, из кода; места, где нужен эксперимент, помечены явно.

---

## 1. Основная идея приложения

Rathole — это **децентрализованный фундамент связи** («decentralised, multi-client communication foundation»), а не мессенджер с фичами. Первый клиент — Rust TUI; в перспективе web/desktop/mobile-клиенты на том же протоколе.

Продуктовые инварианты, которые выводятся из README/AGENTS/architecture:

1. **Нет владельца-сервера.** Идентичность — ключ на устройстве; контакты локальны и односторонни; presence не транслируется никому, кроме разрешённых контактов.
2. **Транспорт Iroh: relay обязателен как страховка, direct P2P — оптимизация.** Встроенный набор релеев — это bootstrap-конфигурация, а не центральная власть.
3. **Строгий версионированный протокол как отдельный слой.** `src/protocol/` не знает про Iroh; CBOR v1, `deny_unknown_fields`, лимит 32 KiB на документ.
4. **Жёсткая дисциплина слоёв.** `domain` не знает про Iroh/Ratatui/ФС; TUI-рендер — чистая функция от пропсов; `UiCommand` применяет только `TuiApp`; сетевой слой — единственный владелец соединений.
5. **Честность утверждений.** `Delivered` = «удалённый runtime принял», не «прочитано» и не «сохранено»; `Connected` = локальный handshake, не presence.

Целевая модель транспорта (совпадает и с `docs/chats/iroh-peer-session-transport-design.md`, и с официальным QUIC-паттерном iroh):

```
один Endpoint на процесс
  └── одна PeerSession на контакт
        └── одно долгоживущее Connection
              └── один bidi-stream на сообщение
```

Это уже реализовано — и это правильно. Проблемы не в выборе модели, а в **политике жизненного цикла**: кто и когда переустанавливает соединение, как выбирается транспорт и подключён ли он вообще.

---

## 2. Карта слоёв и владения

| Слой | Файлы | Владеет | Не знает про |
|---|---|---|---|
| CLI | `src/cli.rs`, `src/main.rs` | аргументы | всё остальное |
| Application bootstrap | `src/application.rs` | identity, storage, logger, env-конфиг транспорта | UI-детали |
| Application orchestration | `src/application/chat_session.rs` | `SessionRuntime`: транспорт, incoming, effect/command шины | рендер |
| Domain | `src/domain/{identity,contact,connection,relay}.rs` | `PeerId`, `Contact`, `ContactConnectionState`, `SelectedPath` | Iroh, Ratatui, ФС |
| Protocol | `src/protocol/{chat,codec,mod}.rs` | CBOR v1 контракт | транспорт |
| Network | `src/network/chat/*` | `Endpoint`, `PeerSession`, соединения, стримы, allowlist | UI |
| Storage | `src/storage/*` | keychain + `contacts.toml` | сеть |
| TUI | `src/tui/*` | `TuiData`, фокус, локальное состояние компонентов, рендер | транспорт |

Поток данных: `UiEffect` (TUI → сессия, `tokio mpsc`, `try_send`) и `UiCommand` (сессия → TUI, `std mpsc`, `try_recv`). Разделяемого состояния между UI и сетью нет — это сильная сторона.

---

## 3. Несущие архитектурные точки опоры

**Опора A. `SessionActor` (`src/network/chat/session.rs`).**
Единственный владелец жизненного цикла пира: очередь, выбор соединения, primary/draining, path-диагностика, shutdown. Вся мутация — на одной tokio-задаче, I/O-задачи отдают результаты через `SessionControl`. Это ровно то, чего требовал design-doc, и это правильное место для политики переподключения.

**Опора B. `delivery.rs` + трейт `DeliveryStream` (`src/network/chat/delivery.rs`, `iroh_stream.rs`).**
Транспортно-нейтральная политика одного обмена: framing, валидация receipt, порядок авторизации, дедлайны, reset. Ошибка стрима изолирована от соединения. Это позволяет менять транспорт и стратегии, не трогая протокол.

**Опора C. `ContactAllowlist` + авторизация по аутентифицированному `EndpointId` (`mod.rs:183-216`, `transport.rs:344-355`).**
CBOR-поле identity не доверяется. Правильно и не требует изменений.

**Опора D. `IrohPathMode` / `ChatTransportConfig` (`mod.rs:65-103`, `transport.rs:249-262`).**
Единственная ручка выбора транспорта. Сейчас — единственная точка интеграции с iroh-политикой путей, и именно она сломана (см. 4.3).

**Опора E. `TuiData` / `UiCommand` / `UiEffect`.**
Направленный, ненаблюдаемый извне поток; ошибки деградируют в статусную строку, а не в блокировку. Хорошая основа, чтобы UI остался пассивным при добавлении reconnect.

**Опора F. Relay-слой (`src/domain/relay.rs` + вкладка Relays).**
**Заявленная, но не существующая опора.** `built_in_relays()` не вызывается нигде, `TuiData.relays` всегда пуст, `ToggleRelay`/`RemoveRelay` не покидают TUI (см. 4.4).

**Опора G. Тестовый каркас (`src/network/chat/tests.rs`, 1239 строк, 25+ тестов).**
Фиксирует инварианты корректно — но **в том числе фиксирует отсутствие переподключения как контракт** (`tests.rs:1098-1123`), и ни один тест не работает через relay (см. 4.5).

---

## 4. Слабые места (по приоритету)

### 4.1 [P0] Переподключение отсутствует полностью — корень жалобы «не могут переподключиться»

`SessionActor::begin_dial` (`session.rs:593-607`):

```rust
async fn begin_dial(&mut self, deadline: Instant) {
    if self.dial_in_progress || self.stopping || self.dial_attempted {
        return;
    }
    self.dial_attempted = true;   // ставится один раз и НИКОГДА не сбрасывается
```

`dial_attempted` присваивается только здесь и инициализируется `false` в конструкторе (`session.rs:314`, `:348`) — других присваиваний в коде нет. Проверено grep’ом по всему `src/`.

Следствия:

1. **Первая попытка — единственная.** `run()` делает её при старте (`session.rs:356-359`), далее — всё.
2. **Потеря соединения не восстанавливается.** `connection_closed` (`session.rs:697-763`) обнуляет `primary`, публикует `Disconnected` и всё. `request_outbound_dial` (`session.rs:279-281`) -> `StartOutboundDial` (`:510-515`) -> `begin_dial` -> немедленный `return`.
3. **Тупик «оба сдались».** Оба клиента стартуют и делают по одной попытке. Адрес пира — `EndpointAddr::new(peer)` без адресов (`transport.rs:137-145`), то есть dial целиком зависит от address lookup (pkarr/DNS `n0`). Если peer ещё не успел опубликоваться (публикация идёт после `bind`), попытка проваливается за 5 с — и **обе стороны навсегда в `Not connected`**, пока кто-то не перезапустит приложение.
4. **Восстановление одностороннее.** Единственный путь назад — входящий dial от партнёра (`accept_loop` -> `session_for_inbound` -> `attach_inbound`, `transport.rs:304-379`, `session.rs:267-272`). Если оба потеряли соединение, дозвониться некому.
5. **Любой сетевой блип убивает чат.** Смена Wi-Fi, sleep/wake ноутбука, рестарт relay — сессия мертва до перезапуска.
6. Контракт «no-retry» задокументирован (`session.rs:274-281`) и защищён тестом `initial_dial_timeout_becomes_not_connected_without_retry` (`tests.rs:1098-1123`). Это осознанное решение, которое в alpha оказалось неверным.

### 4.2 [P0] Бюджет первой попытки 5 с при «пустом» адресе

- `CONNECTION_DIAL_TIMEOUT = 5s` (`mod.rs:49-50`), `dial_addr_for` -> `EndpointAddr::new(peer)`.
- Внутри iroh: `DNS_TIMEOUT = 3s`, `DIAL_ENDPOINT_TIMEOUT = 1.5s` на попытку подключения к релею, `CONNECTION_ATTEMPT_DELAY = 250ms` (Happy Eyeballs) — `iroh-relay-1.0.3/src/defaults.rs:30-42`.
- 5 с — правдоподобный бюджет для «уже прогретого» пира, но не для холодного старта: публикация в pkarr + резолв + TLS до релея + QUIC handshake. В сочетании с отсутствием повторов это делает таймаут фатальным.

### 4.2b [P0] Первый dial стартует раньше, чем endpoint вышел на relay

`Endpoint::bind()` возвращает управление, **не дожидаясь выбора релея** — это явно написано в документации самого API (`iroh-1.0.3/src/endpoint.rs:1347-1354`, комментарий-пример):

```rust
// After this await returns, the endpoint is bound to a local socket.
// It can be dialed, but almost certainly hasn't finished picking a relay.
let endpoint = Endpoint::bind(presets::N0).await?;

// After this await returns we have a connection to at least one relay
// and holepunching should work as expected.
endpoint.online().await;
```

Rathole же сразу после `bind` запускает дозвон по всем контактам (`transport.rs:292-294`):

```rust
for peer in inner.contacts.snapshot().await {
    let _ = inner.ensure_outbound_session(peer).await;
}
```

То есть первый dial идёт в окно, когда у endpoint’а ещё нет релея: relay-путь недоступен, hole punching невозможен, а discovery-запись может быть ещё не опубликована. Это независимое, документально подтверждённое объяснение того, почему **первое** подключение часто проваливается, — и в сочетании с 4.1 оно становится необратимым.

Дополнительно: `Endpoint::online()` может ждать бесконечно при отсутствии WAN (`endpoint.rs:1329-1331`), поэтому его нельзя вызывать без таймаута.

### 4.2c [P1] Уровень endpoint’а не наблюдается вообще

В приложении нет ни одной точки, где читался бы статус самого endpoint’а, хотя iroh 1.0.3 даёт для этого готовые API: `Endpoint::home_relay_status() -> impl Watcher<Value = Vec<RelayStatus>>` (`endpoint.rs:1387`), `RelayStatus::{url, is_connected, last_error}` (`:1893-1921`), `Endpoint::watch_addr()` (`:1273`), `Endpoint::net_report()` (`:1436`), `Endpoint::addr()` (`:1199`), `Watcher` реэкспортирован из `iroh` (`src/lib.rs:291`).

Следствие: и вкладка Relays («Connection: Not checked», захардкожено, `details.rs:151-156`), и общий статус приложения не могут отличить «нет сети», «relay недоступен» и «peer офлайн». Пользователь не может понять, что именно сломано.

### 4.3 [P0] «Выбор транспорта relay/p2p» — не функция, а переменная окружения времени старта

Что есть на самом деле:

- `RATHOLE_IROH_PATH_MODE` читается **один раз** в `application.rs:87-94`; CLI-флага нет (`cli.rs:9-12`); в `src/tui/` нет **ни одного** упоминания `path_mode`/`IrohPathMode` (grep — 0 совпадений).
- Значение живёт в неизменяемом `TransportInner.config` (`transport.rs:43`) и только читается (`:110`, `:159`, `:283`, `:482`).
- Смена режима = **перезапуск процесса** = потеря всей истории (сообщения только в памяти) + новый одиночный dial (см. 4.1). Это и есть наблюдаемое «клиенты теряют связь».
- `relay-only` реализован как `builder.clear_ip_transports()` (`transport.rs:254-257`). В iroh 1.0.3 это буквально «удалить все `TransportConfig::Ip`» (`iroh-1.0.3/src/endpoint.rs:503-507`), то есть режим **запрещает и прямые пути, и hole punching**. Это корректная реализация «только relay», но она не даёт пользователю того, что он ожидает от «выбрать p2p»: **режима «только direct» не существует вообще**, в `parse` принимаются лишь `auto` и `relay-only` (`mod.rs:72-79`).
- `relay-only` никак не связан с вкладкой Relays: набор релеев не меняется, пользователю об этом не сообщается.
- Документация вводит в заблуждение: `src/network/chat/README.md` говорит, что режим «controls path selection policy». Фактически он структурно удаляет IP-транспорты из endpoint’а — это не «политика выбора», а смена состава транспортов.

### 4.4 [P0] Вкладка Relays — мёртвый UI; набор релеев не подключён

- `built_in_relays()` (`domain/relay.rs:22-34`) **не имеет ни одного вызова**; `BUILT_IN_RELAY_SET_VERSION` не читается; `RelayServer` не конструируется больше нигде. Grep подтверждает.
- `TuiData.relays` жёстко `Vec::new()` (`tui/model.rs:98`, `tui/app.rs:112`) -> вкладка **всегда** показывает «No relays configured» (`sidebar.rs:144-151`).
- `UiCommand::ToggleRelay` / `RemoveRelay` применяются локально в `TuiApp` (`app.rs:662-675`) и не порождают `UiEffect`; в `UiEffect` вообще нет relay-варианта (`app.rs:29-34`). `RemoveRelay` разрешён только для `RelaySource::User` — то есть только для релеев, которых не бывает.
- В production-билдер не попадает ни `RelayMap`, ни `RelayMode` (`transport.rs:250-262`); `.relay_mode(...)` встречается только под `#[cfg(test)]`.
- Детали релея показывают захардкоженное `Connection: Not checked` (`details.rs:151-156`) — при этом тест специально проверяет, что панель не заявляет о соединении.
- `rathole relays` печатает «not implemented» (`application.rs:131-137`).

Вывод: пользователь видит интерфейс выбора релея, который физически не может ни на что повлиять. «Сменить канал связи» в приложении невозможно.

Полезно для плана: список из `domain/relay.rs` **совпадает** с набором iroh по умолчанию — `iroh-1.0.3/src/defaults.rs:27-33` (`use1-1`, `usw1-1`, `euc1-1`, `aps1-1`). То есть данные верные, отсутствует только проводка.

### 4.5 [P1] Тесты не покрывают реальный транспорт: ни relay, ни discovery, ни восстановление

Тестовый `bind` (`transport.rs:264-274`, повторено 8 раз в `tests.rs`) всегда:

```rust
.relay_mode(iroh::RelayMode::Disabled)
.clear_ip_transports()
.bind_addr("127.0.0.1:0")
```

То есть все 25+ интеграционных тестов идут **только прямым IP на loopback**. Ни один тест не проверяет: relay-путь, резолв через address lookup, миграцию пути, потерю соединения и восстановление, применение path mode. Именно поэтому классы отказов реального транспорта в alpha «содержат множество погрешностей» — они вне покрытия. Отдельно отмечу хорошую новость: iroh сам по себе эти сценарии переживает (см. 5).

### 4.6 [P1] Сообщение теряется при обрыве, причины не видны

- До admission TUI честно отказывает и сохраняет черновик (`app.rs:847-885`, статус «Peer is not connected») — это корректно.
- После admission при обрыве `connection_closed` (`session.rs:747-762`) и `start_next_if_possible` (`session.rs:538-541`) завершают доставку ошибкой, `map_delivery` сворачивает **всё** в `DeliveryState::Failed` (`chat_session.rs:411-418`). В UI видно только ` · Failed` (`chat.rs:291-300`); конкретика (`RejectionCode`, «connection lost», protocol violation) остаётся только в JSONL.
- Outbox/retry/дедупликации нет: `UiEffect` имеет 4 варианта (`app.rs:29-34`), `grep retry|resend|outbox|backoff|redial` по `src/` не даёт ни одного попадания вне комментария «no-retry contract».
- Это согласовано с предупреждением design-doc: retry без dedup по `message_id` создаёт дубликаты. Поэтому автоматический retry **доставки** в этом плане не предлагается — только переустановка **соединения**.

### 4.7 [P1] Один активный исходящий stream на пира

`SessionActor.active: Option<ActiveDelivery>` (`session.rs:312`) и `start_next_if_possible` (`:519-548`) означают ровно один параллельный обмен на контакт. При отправке N сообщений подряд задержка аддитивна (N × RTT), хотя QUIC рассчитан на множество параллельных bidi-stream’ов. Это согласуется с жалобой «сообщения приходят с задержкой». Дефолтный `QuicTransportConfig` iroh не ограничивает лимит стримов единицей.

### 4.8 [P2] Мелкие, но реальные дефекты

- **Бюджет входящих сессий не возвращается.** `session_permit` (`session.rs:304`) живёт до `shutdown` (`:816`); сессии входящих пиров не завершаются никогда, поэтому после 64 различных входящих пиров новые соединения отклоняются (`transport.rs:357-367`).
- **Ранние path-события теряются.** `refresh_selected_path` требует `state == Connected` (`session.rs:922-928`), поэтому события, пришедшие до публикации `Connected`, отбрасываются.
- **Удаление контакта блокируется на время dial.** `chat_session.rs:357-363` отказывает, пока контакт `Connecting` — до 5 с ожидания без обратной связи.
- **Нет наблюдаемости причины.** Details не показывает ни число попыток, ни последнюю ошибку, ни время до следующей попытки; релеи — `Not checked`.
- **`RelayOnly` не объясняется пользователю** ни в UI, ни в статусе.

---

## 5. Что даёт iroh 1.0.3 (проверено по исходникам и документации)

Ключевое: **сам iroh уже устойчив**, приложение просто не пользуется этим и добавляет поверх собственную хрупкость.

**Сборка endpoint’а.**
`presets::N0` = `Minimal` + `PkarrPublisher::n0_dns()` + `PkarrResolver::n0_dns()` + `DnsAddressLookup::n0_dns()` + `default_relay_mode()` (`iroh-1.0.3/src/endpoint/presets.rs:116-145`). `default_relay_mode()` = `RelayMode::Default` вне тестов (`src/endpoint.rs:1981-1987`).
`RelayMode::{Disabled, Default, Staging, Custom(RelayMap)}` (`src/endpoint.rs:1925-1937`); `RelayMode::relay_map()` даёт карту (`:1941-1948`); есть удобный конструктор `RelayMode::custom(impl IntoIterator<Item = RelayUrl>)` (`:1962-1966`) — именно он нужен для B4. Полезно знать: `IROH_FORCE_STAGING_RELAYS` (`:1970`) переключает дефолт на staging; тесты и CI не должны случайно его подхватывать.
`presets::N0DisableRelay` = `N0` + `RelayMode::Disabled` (`presets.rs:185-195`) — это **готовый пресет «только IP»**: relay выключен, а DNS address lookup публикует IP-адреса. Именно он закрывает отсутствующий режим «p2p/direct-only».
`clear_ip_transports()` (`src/endpoint.rs:503-507`) и симметричный `clear_relay_transports()` (`:509-514`).

**Адрес и подключение.**
`EndpointAddr::new(id)` — «no network level addresses… still usable with an address lookup service to establish a connection» (`iroh-base-1.0.3/src/endpoint_addr.rs:92-101`); есть `with_relay_url` (`:111-115`), `with_ip_addr` (`:117-121`), `with_addrs` (`:123-129`).
`Endpoint::connect(addr, alpn)` = `connect_with_opts` + await `Connecting` (`src/endpoint.rs:1052-1071`). Ошибки: `ConnectError::{Connect{source: ConnectWithOptsError}, Connecting{source: ConnectingError}, Connection{source: ConnectionError}}` (`:932-942`).
`Builder::transport_config(QuicTransportConfig)` (`:669-672`), `Builder::relay_mode(...)` (`:557+`), `Builder::alpns(...)` (`:535-538`), `Builder::secret_key(...)` (`:524-527`) — то есть режим и релеи настраиваются на этапе bind, **per-endpoint**, а не per-connection. Отсюда требование rebind для смены режима (B7).

Для тестов без сети: `Builder::clear_address_lookup()` (`:585-588`) и `Builder::address_lookup(impl AddressLookupBuilder)` (`:605-608`) позволяют заменить n0-дискавери на `iroh::address_lookup::MemoryLookup` (`src/address_lookup/memory.rs:75`, `new()` `:105`, `add_endpoint_info(...)` `:184`; реэкспорт — `src/address_lookup.rs:127`). Это делает C1 реализуемым полностью локально.

**Живучесть соединения (по коду iroh).**
`HEARTBEAT_INTERVAL = 5s` (`src/socket.rs:109`), `PATH_MAX_IDLE_TIMEOUT = 15s` (`:117`), `RELAY_PATH_MAX_IDLE_TIMEOUT = 30s` (`:129`), `UPGRADE_INTERVAL = 60s` — периодическая попытка улучшить путь (`src/socket/remote_map/remote_state.rs:68`), `ACTOR_MAX_IDLE_TIMEOUT = 60s` (`:73`). Применяются в `QuicTransportConfigBuilder::new()`: `keep_alive_interval`, `default_path_keep_alive_interval`, `default_path_max_idle_timeout`, `max_concurrent_multipath_paths`, `max_remote_nat_traversal_addresses`, `server_handshake_migration(true)` (`src/endpoint/quic.rs:150-160`).

Практический вывод: смена Wi-Fi, мобильная сеть, короткие обрывы и миграция relay→direct — это то, что iroh обрабатывает сам (в коде прямо указано, что 15 с выбраны как «3× heartbeat с запасом на WiFi reconnect 2-5s»). Приложение не должно этому мешать — и не мешает. Но приложение **обязано** само переустанавливать логическую сессию, когда закрылось само `Connection`: iroh автоматического redial не делает.

**Path-наблюдаемость.** `Connection::path_events()` уже используется (`session.rs:1022`). `PathEvent` имеет ровно четыре варианта — `Opened { id, remote_addr, local_addr }`, `Closed { id, remote_addr, local_addr, last_stats }`, `Selected { id, remote_addr, local_addr }`, `Lagged { missed }` — и все они `#[non_exhaustive]` (`iroh-1.0.3/src/socket/remote_map/remote_state/path_watcher.rs:52-104`); буфер событий — 8 (`:49`). Текущий обработчик `path_event_details` корректно имеет catch-all и перечитывает снапшот `Connection::paths()` + `path.is_selected()` (`path_diagnostics.rs:36-52`, `:82-88`) — подход правильный. Замечание: `PathEvent::Closed` несёт `last_stats`, которые Rathole не логирует, — полезный материал для диагностики обрывов (E3). Также `local_addr` есть во всех трёх вариантах, но не используется.
`Connection::closed()` типизирован как `noq::ConnectionError` (реэкспорт, `src/endpoint/connection.rs:43`); сейчас Rathole форматирует его в строку (`session.rs:1012-1016`), что теряет структуру — см. A8/D3.

**Таймауты релея.** `DIAL_ENDPOINT_TIMEOUT=1500ms`, `DNS_TIMEOUT=3s`, `CONNECTION_ATTEMPT_DELAY=250ms`, `RESOLUTION_DELAY=50ms` (`iroh-relay-1.0.3/src/defaults.rs:30-52`).

**Документация iroh (канонический домен — `docs.iroh.computer`).**

- NAT traversal: <https://docs.iroh.computer/concepts/nat-traversal> — «relay используется для первого контакта, direct — при возможности, при неудаче автоматический откат на relay»; там же порядок величин: «roughly 9 out of 10 network configurations allow a direct connection».
- Relays: <https://docs.iroh.computer/concepts/relays>; подключение своих релеев: <https://docs.iroh.computer/add-a-relay> и <https://docs.iroh.computer/deployment/dedicated-infrastructure>.
- Адресация: <https://docs.iroh.computer/concepts/address-lookup>, <https://docs.iroh.computer/concepts/endpoints>.
- QUIC/протоколы: <https://docs.iroh.computer/protocols/using-quic> — один connection, много bidi-stream’ов; <https://docs.iroh.computer/protocols/writing-a-protocol> — переиспользование connection, дешёвые стримы.
- FAQ: <https://docs.iroh.computer/about/faq>; диагностика: <https://docs.iroh.computer/troubleshooting>.
- Rust API: <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.Endpoint.html> (`online`, `home_relay_status`, `watch_addr`, `net_report`), <https://docs.rs/iroh/1.0.3/iroh/endpoint/enum.RelayMode.html>, <https://docs.rs/iroh/1.0.3/iroh/endpoint/struct.QuicTransportConfig.html>.
- Репозиторий: <https://github.com/n0-computer/iroh>.

Отдельно важно для продукта: официальная документация по релеям прямо говорит, что **публичные релеи n0 предназначены для разработки и тестирования, а не для production-нагрузки**, и предлагает аутентифицированные shared/dedicated релеи. Для alpha это приемлемо, но должно быть явно сказано в `README`/`CHANGELOG` — сейчас `domain/relay.rs` называет их «initial production relays», что вводит в заблуждение.

---

## 6. Целевой дизайн

### 6.1 Инвариант доступности

> Пока контакт существует в локальном allowlist, приложение живо, а транспортный режим не запрещает достижимость, сессия контакта обязана **сама** стремиться к `Connected` — без действий пользователя и без перезапуска.

Владелец политики — `SessionActor` (опора A): он уже единственный владелец жизненного цикла, знает про закрытие соединения и уже имеет собственный select-цикл. UI остаётся полностью пассивным — это сохраняет архитектуру и не создаёт второго источника правды.

### 6.2 Состояния

Внешняя тройка состояний сохраняется (`Connecting | Connected | NotConnected`) — это граница, зафиксированная в `domain::connection` и в openspec-спеках. Внутри `SessionActor` появляется явный план попыток:

```
Disconnected --(план: next_at)--> Connecting(attempt n) --ok--> Connected
      ^                                    |
      |                                    +--err--> Disconnected (schedule backoff)
      |                                                      |
      +------------------------------------------------------+
```

Правила:

- `Connected` — как сейчас: handshake + любая рабочая path (relay или direct). Диагностика пути по-прежнему не гейтит доставку (требование `nonblocking-direct-path-upgrade` сохраняется).
- `Connecting` — пока попытка реально в полёте; в остальное время `NotConnected`.
- Backoff: 1s → 2s → 4s → 8s → 15s → 30s (cap), jitter ±20 %, чтобы два пира не били синхронно.
- Любой успех (в том числе входящий `Attach`) сбрасывает счётчик и отменяет запланированную попытку.
- Явное действие пользователя («Reconnect») сбрасывает backoff и пытается немедленно.
- Попытки прекращаются при `Shutdown` и при удалении контакта (сессия удаляется из map) — то есть ровно там же, где сейчас.

### 6.3 Транспорт как данные, а не как переменная окружения

`IrohPathMode` расширяется до трёх честных режимов:

| Режим | Реализация | Что это значит |
|---|---|---|
| `auto` (по умолчанию) | `presets::N0` + явный `RelayMode::Default` | relay + прямой путь, iroh выбирает сам |
| `relay-only` | `presets::N0` + `clear_ip_transports()` + `RelayMode::Default` | только relay; прямой путь и hole punching запрещены |
| `direct-only` (новый, «p2p») | `presets::N0DisableRelay` | relay выключен, discovery публикует IP; работает в LAN/с публичным IP, **не работает за симметричным NAT** — UI обязан это сказать |

Смена режима в рантайме требует **rebind** `Endpoint` (транспорты задаются на bind, не per-connection — `src/endpoint.rs:557`, `:669`), но `SecretKey` сохраняется, поэтому `EndpointId` не меняется и контакты остаются валидными. Это допустимо **только после** реализации 6.1: rebind рвёт все соединения, и без reconnect’а приложение снова окажется в тупике. Отсюда жёсткая зависимость: **Этап A до Этапа B**.

### 6.4 Релеи как данные

`domain::relay::built_in_relays()` становится источником правды для `RelayMode::Custom(RelayMap)`, а вкладка Relays — реальным отображением этого списка. Обязательный предохранитель: если итоговый `RelayMap` пуст (все релеи выключены) — падать обратно на `RelayMode::Default` и сообщать об этом, иначе `auto` теряет транспорт целиком.

---

## 7. План изменений

### Этап A — восстановление связи (P0-1, P0-2, P2-3)

| # | Файл | Изменение |
|---|---|---|
| A1 | `src/network/chat/session.rs` | Заменить `dial_attempted: bool` на `DialSchedule { attempts: u32, in_flight: bool, next_at: Option<Instant> }`. `begin_dial` больше не блокируется навсегда: проверяет `in_flight`/`stopping`, планирует `next_at` при следующей попытке. |
| A2 | `src/network/chat/session.rs` | Добавить в `run()` четвёртую ветку `select!`: `_ = time::sleep_until(next_at), if next_at.is_some()` -> немедленный `begin_dial`. Соблюсти `biased`, чтобы control не голодал. |
| A3 | `src/network/chat/session.rs` | `SessionControl::DialFinished(Err)` — планировать следующую попытку с backoff+jitter и оставаться в `NotConnected` (вместо «навсегда Disconnected»). Логировать `dial_retry_scheduled` с `attempt` и `backoff_ms`. |
| A4 | `src/network/chat/session.rs` | `connection_closed` при потере primary — немедленно планировать попытку (минимальная задержка 0–1 с), а не завершать жизненный цикл. |
| A5 | `src/network/chat/session.rs` | `attach_connection` (любой origin) — сбросить `attempts`, очистить `next_at`, снять `in_flight`-остатки. |
| A6 | `src/network/chat/mod.rs` | Константы backoff (`DIAL_BACKOFF_MIN/MAX`, jitter) рядом с `CONNECTION_DIAL_TIMEOUT`. Добавить в `ChatTransportConfig` политику ретраев, чтобы тесты могли её укорачивать (как сейчас делают с `dial_timeout`). |
| A7 | `src/network/chat/mod.rs` | Увеличить `CONNECTION_DIAL_TIMEOUT` до 10–15 с для первой попытки (обосновано `DNS_TIMEOUT=3s` + relay dial 1.5 с + handshake), либо ввести отдельные `FIRST_DIAL_TIMEOUT`/`REDIAL_TIMEOUT`. |
| A7b | `src/network/chat/transport.rs` | Не начинать первый dial до готовности релея: `tokio::time::timeout(ONLINE_TIMEOUT, endpoint.online())` перед `ensure_outbound_session` в `bind` (или в `SessionActor` перед первой попыткой). `online()` без таймаута может ждать бесконечно без WAN (`endpoint.rs:1329-1331`) — таймаут обязателен; по его истечении продолжать в обычном режиме retry из A1–A5. Это устраняет гонку из 4.2b. |
| A8 | `src/network/chat/mod.rs`, `src/domain/connection.rs` | Расширить `PeerConnectionEvent` диагностикой: `attempt: u32`, `retry_in: Option<Duration>`, `last_error: Option<String>`. Runtime-only, в storage/протокол не попадает. |
| A9 | `src/tui/app.rs`, `src/tui/model.rs`, `src/tui/components/details.rs` | Показывать в Details: «Attempt 3 · next in 4s · last error: …» для `NotConnected`/`Connecting`. Сохранить правило «нет устаревшего пути» из `contact-connection-diagnostics`. |
| A10 | `src/network/chat/mod.rs`, `src/network/chat/transport.rs`, `src/application/chat_session.rs`, `src/tui/*` | Явное действие «Reconnect»: `UiEffect::RetryContact { peer_id }` -> `ChatClient::request_dial(peer_id)` -> `SessionControl::StartOutboundDial` с принудительным сбросом backoff. Пункт контекстного меню контакта. |
| A11 | `src/network/chat/tests.rs` | Заменить `initial_dial_timeout_becomes_not_connected_without_retry` на `failed_dial_is_retried_with_bounded_backoff`; добавить: `retry_stops_on_shutdown`, `retry_stops_when_contact_removed`, `connection_loss_triggers_redial_and_reconnects`, `successful_inbound_attach_cancels_pending_retry`, `backoff_is_capped_and_jittered`. |

### Этап B — честный выбор транспорта (P0-3, P0-4, P1-5 частично)

| # | Файл | Изменение |
|---|---|---|
| B1 | `src/network/chat/mod.rs` | `IrohPathMode { Auto, RelayOnly, DirectOnly }`; `parse`/`as_str`/тесты. `PATH_MODE_ENV` продолжает работать для диагностики, но перестаёт быть единственным входом. |
| B2 | `src/network/chat/transport.rs` | Вынести построение endpoint’а в чистую функцию `endpoint_builder(config, secret_key) -> Builder`, чтобы её можно было тестировать и переиспользовать при rebind. Явно задавать `RelayMode` для `Auto`/`RelayOnly` (не полагаться на дефолт пресета) и использовать `presets::N0DisableRelay` для `DirectOnly`. |
| B3 | `src/domain/relay.rs` | Сделать набор релеев данными: `RelayServer { url, source, enabled }`, `built_in_relays()` используется реально, оставить `BUILT_IN_RELAY_SET_VERSION` как версию миграции. Добавить конверсию в `Vec<RelayUrl>`. |
| B4 | `src/network/chat/transport.rs` | Применять `RelayMode::Custom(RelayMap)` из B3; при пустом/невалидном наборе — fallback на `RelayMode::Default` + предупреждение в лог и в UI. |
| B5 | новый `src/storage/relays_toml.rs` (по образцу `contacts_toml.rs`), `src/storage/mod.rs` | Персистентность пользовательских релеев и флагов `enabled`. Публичная конфигурация — в data dir, секреты не затрагиваются. |
| B6 | `src/tui/model.rs`, `src/application.rs` | Заполнять `TuiData.relays` из конфигурации (сейчас жёстко пусто). |
| B7 | `src/tui/app.rs`, `src/tui/components/overlay.rs`, `src/application/chat_session.rs`, `src/network/chat/transport.rs`, `src/network/chat/mod.rs` | `UiEffect::SetPathMode(IrohPathMode)` + `UiCommand::RelayToggled/RelayRemoved` -> `ChatTransport::rebind(config)`: закрыть старый `Endpoint`, создать новый с тем же `SecretKey`, перезапустить accept loop, пересоздать `PeerSession` по актуальному allowlist. Освобождать старый endpoint после дренажа. |
| B8 | `src/tui/components/details.rs` | Показывать текущий режим транспорта рядом с наблюдаемым путём (сейчас режим нигде не виден), и честное предупреждение для `DirectOnly`/выключенных релеев. |
| B9 | `Justfile`, `docs/diagnostics.md`, `src/network/chat/README.md` | Уточнить семантику `relay-only` (структурное удаление IP-транспортов, запрет hole punching); добавить `just run-direct`; исправить формулировку «controls path selection policy». |

### Этап C — покрытие реального транспорта (P1-5)

| # | Файл | Изменение |
|---|---|---|
| C1 | `src/network/chat/tests.rs` | Тесты discovery-пути **без сети**: `presets::Minimal` + `clear_address_lookup()` + `address_lookup(MemoryLookup)` + `RelayMode::Disabled`, регистрация `EndpointInfo` через `MemoryLookup::add_endpoint_info`. Проверяем, что dial по «пустому» `EndpointAddr` резолвится (а не падает) и что повторная попытка после промаха резолва succeeds. |
| C2 | `src/network/chat/tests.rs` | Тест восстановления: установить сессию через `test_routes`, принудительно закрыть соединение/`drop_session_for_test`, убедиться в `Disconnected -> Connecting -> Connected` и что исходящее сообщение снова доставляется. |
| C3 | `src/network/chat/tests.rs` | Тест `endpoint_builder` (из B2): для каждого режима проверить состав транспортов и наличие/отсутствие relay-карты. |
| C4 | `src/network/chat/tests.rs` | Тест «rebind сохраняет `EndpointId` и восстанавливает сессии» (зависит от A). |
| C5 | `docs/diagnostics.md` | Расширить двухмашинный acceptance-чеклист: одновременный старт двух клиентов; смена Wi-Fi; sleep/wake; обрыв на 30 с; смена режима на лету. Инструмент — существующие JSONL-фильтры. |

### Этап D — доставка и надёжность сообщений (P1-6, P1-7)

| # | Файл | Изменение |
|---|---|---|
| D1 | `src/network/chat/session.rs` | Заменить `active: Option<ActiveDelivery>` на набор активных доставок с общим лимитом (`MAX_CONCURRENT_STREAMS_PER_PEER`, напр. 8). Сохранить FIFO-порядок admission, ровно один terminal outcome на сообщение, текущую семантику `QueueFull`. **Требует предварительного решения по порядку доставки — см. примечание ниже.** |
| D2 | `src/network/chat/mod.rs`, `src/network/chat/README.md` | Уточнить документацию: `OUTGOING_QUEUE_CAPACITY` — это очередь **admission**, а «FIFO per peer» описывает порядок начала попыток, а не порядок завершения. После D1 порядок завершения становится недетерминированным, и это должно быть сказано явно, иначе протокол начнут воспринимать как упорядоченный. |
| D3 | `src/tui/model.rs`, `src/application/chat_session.rs`, `src/tui/components/chat.rs` | Причина отказа после admission: хранить `DeliveryState::Failed { reason }` (или отдельное поле) и показывать её в метаданных сообщения вместо безымянного `Failed`. |
| D4 | (отдельная задача, вне этого плана) | Durable outbox + dedup по `message_id` на получателе — **только вместе**, как требует design-doc. Явно не делать в этом заходе, чтобы не создавать дубликаты. |

> **Примечание к D1 (обязательно прочитать до реализации).** Сериализация `active: Option<ActiveDelivery>` сейчас **де-факто обеспечивает порядок** сообщений у получателя: в CBOR v1 нет ни sequence-номера, ни окна переупорядочивания. Поэтому распараллеливание — не изолированное улучшение latency, а изменение наблюдаемой семантики продукта. Варианты, требующие явного выбора:
>
> 1. **Оставить сериализацию** (текущее состояние). Для 1:1 текстового чата latency одного round-trip на сообщение приемлема; отказ от изменения — легитимный вариант.
> 2. **Пайплайн с сохранением порядка**: до N стримов в полёте + sequence-номер в кадре и небольшой reorder-буфер на получателе. Требует protocol v2: `deny_unknown_fields` в `ChatFrame` означает, что добавление поля ломает совместимость со старым клиентом.
> 3. **Параллельно без гарантии порядка** и явная документация этого факта. Для переписки, скорее всего, неприемлемо: сообщения будут визуально переставляться.
>
> Решение по протоколу принимается **до** кода D1; D2 фиксирует итог в документации.


### Этап E — гигиена и наблюдаемость

| # | Файл | Изменение |
|---|---|---|
| E1 | `src/domain/relay.rs`, `src/tui/*`, `src/application.rs` | Либо подключить relay-слой (Этап B), либо удалить его из UI и из кода. Сейчас вкладка Relays и `rathole relays` обещают функциональность, которой нет. |
| E2 | `src/tui/components/details.rs`, `src/network/chat/transport.rs`, `src/tui/app.rs` | Заменить захардкоженное `Connection: Not checked` реальным статусом из `Endpoint::home_relay_status()` (`RelayStatus::{url, is_connected, last_error}`, `endpoint.rs:1387`, `:1893-1921`) через `Watcher` (`iroh::Watcher`, `lib.rs:291`). Показывать по каждому релею: connected / last error, и отдельно — уровень endpoint’а («нет связи с релеем» vs «peer офлайн»). Не заявлять непроверенное. |
| E2b | `src/network/chat/transport.rs`, `src/domain/connection.rs`, `src/tui/components/footer.rs` | Добавить в наблюдаемую модель endpoint-уровневый статус (релеи подключены/нет, текущий `EndpointAddr` из `watch_addr()`), чтобы статусная строка могла отличить сетевую проблему от офлайн-пира. |
| E3 | `src/network/chat/session.rs`, `src/logging.rs` | События `dial_retry_scheduled`, `session_recovering`, `path_mode_applied`; проверить, что `docs/diagnostics.md` их описывает. |
| E4 | `src/network/chat/session.rs` | Освобождать/ограничивать по TTL «мёртвые» входящие сессии, чтобы бюджет `MAX_INBOUND_SESSIONS` возвращался (сейчас пермит держится до shutdown). |
| E5 | `src/network/chat/session.rs` | `refresh_selected_path` — принимать path-события, пришедшие в `Connecting`/сразу после attach, не меняя внешнее состояние. |
| E6 | `AGENTS.md`, `docs/architecture.md`, `src/network/chat/README.md` | Обновить контракты: «восстановление сессии» как обязанность сетевого слоя; новый инвариант вместо «no-retry contract». |
| E7 | `src/domain/relay.rs`, `README.md`, `CHANGELOG.md` | Исправить формулировку «The initial production relays operated by n0» на честную: это публичные dev/test-релеи n0, не предназначенные для production-нагрузки (см. <https://docs.iroh.computer/add-a-relay>). |
| E8 | `src/network/chat/transport.rs`, `src/network/chat/README.md` | Проверить и задокументировать, что `bind()` не означает готовность релея, а `Endpoint::online()` — означает (с оговоркой про отсутствие WAN). |

---

## 8. Порядок и зависимости

```
Этап A (переподключение)  ──┐
                            ├──► Этап B (транспорт + релеи + rebind)
Этап C1/C2/C3 (тесты)  ─────┘         │
                                      ▼
                            Этап D (параллельные стримы, причины ошибок)
                                      │
                                      ▼
                            Этап E (гигиена, docs)
```

- A — фундамент: без него B7 (rebind) гарантированно ломает связь, а жалоба «не могут переподключиться» не уходит.
- B1/B2/B3/B4/B6 можно делать параллельно A (они не конфликтуют по файлам, кроме `transport.rs`).
- D1 независим ни от чего, но повышает ценность A (быстрее восстановление заметнее).
- Минимальный релизный набор для снятия основных жалоб: **A1–A7b, A11, B1, B2, B9, E1 (частично)**.

---

## 9. Верификация

**Автоматическая.**

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

Новые тесты перечислены в A11, C1–C4. Обязательные отрицательные сценарии: retry прекращается при shutdown и при удалении контакта; backoff ограничен сверху; входящий attach отменяет запланированный dial; недоставленное сообщение не дублируется при переподключении.

**Полуавтоматическая (две машины/две сети).** По `docs/diagnostics.md`, пары JSONL через `RATHOLE_LOG_FILE`:

| Сценарий | Ожидаемый результат |
|---|---|
| Одновременный холодный старт обоих клиентов | Оба доходят до `Connected`; в логе видны попытки и backoff, а не одна финальная ошибка |
| Холодный старт без сети, затем включение сети | Dial не сгорает: endpoint дожидается релея, сессия доходит до `Connected` без перезапуска |
| Задержка старта второго клиента на 60 с | Первый самостоятельно дозванивается, без перезапуска |
| Смена Wi-Fi/сети на одном клиенте | Сессия восстанавливается; `message_delivery_settled` после короткого окна |
| Sleep/wake ноутбука (> 60 с) | Ре-диал после пробуждения, `Connected` без действий пользователя |
| Обрыв 30 с (отключить сеть) | После возврата — `Connected`, отправка снова работает |
| Смена режима на лету (`auto` -> `relay-only` -> `auto`) | `EndpointId` не меняется, контакты остаются, сессии восстанавливаются, путь в Details меняется |
| Отправка 10 сообщений подряд | Задержка не аддитивна (после Этапа D) |
| Выключить все релеи | Понятный fallback/предупреждение, а не «тихая» потеря транспорта |
| Релей недоступен (заблокировать домен релея) | Endpoint-статус говорит «нет связи с релеем», а не сваливает вину на пира |

**Метрики (из JSONL):** время от старта до первого `Connected`; число попыток на контакт; время восстановления после разрыва; доля `message_delivery_settled` со статусом `delivered`; распределение `path_kind` (`relay` / `direct_ip`).

---

## 10. Открытые решения (нужно подтверждение)

| # | Вопрос | Рекомендация |
|---|---|---|
| Q1 | Вводим ли автоматический reconnect? Он **противоречит** архивному non-goal «no automatic retry» и зафиксированному тесту. | **Да**, в виде переустановки соединения с bounded backoff + jitter. Автоматический retry **доставки** не вводим (нет dedup). Тест и openspec-спеку переписать осознанно. |
| Q2 | Делаем ли смену транспорта в рантайме? Это требует rebind `Endpoint` (разрыв всех соединений) и зависит от Q1. | **Да**, после Этапа A: `EndpointId` сохраняется, поэтому rebind безопасен и предсказуем. Альтернатива «оставить env + перезапуск» прямо воспроизводит текущую жалобу. |
| Q3 | Вводим ли третий режим `direct-only` («p2p») на базе `presets::N0DisableRelay`? | **Да**, с честным предупреждением в UI: без relay не работает за симметричным NAT. Иначе «выбор p2p» остаётся невозможным. |
| Q4 | Подключаем ли релеи как данные (`RelayMode::Custom` из built-in списка + персистентность), или оставляем дефолты n0 и просто удаляем вкладку Relays? | **Подключить** (B3–B7): список уже совпадает с `iroh::defaults`, стоимость невелика, а вкладка перестаёт быть мёртвой. Если объём нежелателен — минимальный вариант: удалить вкладку и `domain/relay.rs` (E1). |
| Q5 | Объём этого захода: только A (связь) или A+B (связь + честный транспорт)? | **A+B+E1**, D — следующим заходом. |
| Q6 | Увеличиваем ли `CONNECTION_DIAL_TIMEOUT` для первой попытки (A7) и вводим ли ожидание `Endpoint::online()` перед первым dial (A7b)? | **Да** к обоим: 10–15 с для первой попытки и `online()` под таймаутом. Точные значения подтвердить экспериментом на двух машинах (A7b устраняет документально подтверждённую гонку из 4.2b). |

---

## 11. Состояние реализации

Проверено: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (217 тестов, 0 падений).

### Этап A — восстановление связи: выполнено

| # | Что сделано | Где |
|---|---|---|
| A1–A5 | `dial_attempted` заменён на `DialPlan { in_flight, failures, next_at, last_error }`; появление таймерной ветки в `select!`; повтор с backoff+jitter; немедленный ре-диал после потери соединения; сброс плана при любом успешном attach | `src/network/chat/session.rs` |
| A6, A7 | `DialRetryPolicy` в `ChatTransportConfig`; `CONNECTION_DIAL_TIMEOUT` 5 s → 10 s с обоснованием | `src/network/chat/mod.rs` |
| A7b | Ограниченное ожидание `Endpoint::online()` перед первой попыткой, только для режимов с релеями | `src/network/chat/session.rs`, `transport.rs` |
| A8, A9 | `PeerConnectionEvent` несёт `dial_failures`, `next_dial_at`, `last_dial_error`; `ContactRecovery` в domain; Details показывает «Attempts / Next attempt / Last error» | `mod.rs`, `src/domain/connection.rs`, `src/tui/application` |
| A10 | Пункт «Reconnect» в контекстном меню контакта → `ChatClient::request_dial` → немедленная попытка со сбросом backoff | `src/tui/app.rs`, `src/network/chat/transport.rs`, `src/application/chat_session.rs` |
| A11 | Замена теста «no-retry» на `failed_dial_is_retried_until_the_peer_becomes_reachable`, `lost_connection_triggers_redial`, `retry_stops_on_shutdown`, `retry_stops_when_contact_is_removed`, `explicit_reconnect_attempts_without_waiting_for_backoff`, `failed_dial_publishes_retry_diagnostics` + unit-тесты backoff/jitter/`DialPlan` | `src/network/chat/tests.rs`, `session.rs` |

### Этап B — честный выбор транспорта: выполнено

| # | Что сделано | Где |
|---|---|---|
| B1, B2 | Три режима (`auto`, `relay-only`, `direct-only`); `IrohPathMode::transport_plan()` как единственное определение состава транспортов; `endpoint_builder()` — единственная точка трансляции политики в билдер Iroh | `src/network/chat/mod.rs`, `transport.rs` |
| B3–B5 | `RelayServer { url, source, enabled }`; `built_in_relays()` реально используется; `relays_toml.rs` с атомарной записью, дедупликацией и версией набора | `src/domain/relay.rs`, `src/storage/relays_toml.rs` |
| B4 | `RelayMode::Custom` из включённых локальных релеев; пустой набор → откат на встроенную карту Iroh с предупреждением | `src/network/chat/transport.rs` |
| B6–B8 | `TuiData.relays` и `TuiData.transport_mode` заполняются из конфигурации; меню Relays переключает режим и управляет релеями по URL; Details показывает режим рядом с наблюдаемым путём | `src/application.rs`, `src/tui/*` |
| B7 | `rebind` транспорта: `SessionRuntime` хранит `SecretKey` и текущий конфиг, при смене режима/релеев связывает новый endpoint и закрывает старый; при ошибке конфигурация откатывается, работающий endpoint не трогается | `src/application/chat_session.rs` |
| B9 | `just run-direct`/`rd`; обновлены `src/network/chat/README.md`, `docs/diagnostics.md`, `docs/architecture.md`, `README.md`, `CHANGELOG.md`, `AGENTS.md` | — |

### E1 — relay-слой подключён: выполнено

Вкладка Relays перестала быть декоративной: список берётся из локальной конфигурации, включение/выключение и добавление релеев персистентны и приводят к перестройке endpoint'а. Удалены фиктивные `UiCommand::ToggleRelay`/`RemoveRelay`, применявшиеся только внутри TUI. `rathole relays` теперь печатает конфигурацию и режим вместо «not implemented». Захардкоженное `Connection: Not checked` убрано: панель сообщает только конфигурацию и не заявляет непроверенную достижимость.

Дополнительно найдено и исправлено при реализации: в `~/.config/rathole/relays.toml` может лежать файл **другой схемы** (`selected`/`selection_attempted`), который раньше приводил бы к отказу запуска. Загрузка релеев теперь не фатальна: ошибка чтения логируется, используется встроенный набор, файл не перезаписывается. Версия файла принимается, если она не новее поддерживаемой.

### Что осталось — backlog

Владелец продукта решил оставить эти пункты как backlog: код по ним не менялся. Раздел выше (§7, этапы C/D/E) остаётся проектным описанием, а не назначенной работой.

Единый список. «Источник» — откуда взят пункт; «блокер» — что мешает начать; «готово, когда» — наблюдаемый критерий. Пункты 5 и 6 добавлены при разборе веток (§13) и опираются на идеи из `archive/relay-management`; там нет ни одной из остальных задач — проверено по всем четырём разобранным веткам.

| № | Пункт | Источник | Блокер | Готово, когда |
|---|---|---|---|---|
| 1 | Санитизация текста перед терминалом: `SafeTerminalText` с единственным конструктором, поля `MessageView.body`, `RelayView.url`, `ContactRecovery::last_dial_error` и статус переходят на него | §12.3, приоритет владельца | нет | управляющий символ в теле сообщения, URL релея или строке ошибки от пира не влияет на терминал; «забыл санитизировать» — ошибка компиляции |
| 2 | Отказ закрытия предыдущего endpoint при перестройке транспорта всплывает как ошибка, а не только запись в лог | §12.3a | нет | при неудачном shutdown старого endpoint пользователь видит смену режима как неуспешную |
| 3 | Причина отказа доставки видна в UI, а не только в JSONL | §11 D3 | нет | отказ после admission показывает причину, а не безымянное `Failed` |
| 4 | Параллельные исходящие потоки на контакт | §11 D1 | **решение о порядке доставки** (§7, примечание к D1) — без него не начинать | несколько сообщений отправляются без аддитивной задержки; порядок на приёме определён и протестирован |
| 5 | Реальная достижимость релеев: `Endpoint::home_relay_status()` + `RelayStatus::{is_connected, last_error}` | §11 E2; идея — `archive/relay-management` (`src/network/relay_health/*`, 739 строк) | нет; реализацию писать заново | панель показывает наблюдённое состояние релея, а не только конфигурацию |
| 6 | Менеджер релеев: транзакция «сохранить настройку + применить», с откатом при ошибке | `archive/relay-management` (`src/application/relay_manager.rs`, 464 строки) | нет; писать поверх схемы `relays.toml` v2 | смена набора релеев либо применяется целиком, либо не меняет ни диск, ни работающий endpoint |
| 7 | Тест discovery-пути без сети (`presets::Minimal` + `clear_address_lookup` + `MemoryLookup`) | §11 C1 | нет | тест находит пира через lookup, не используя loopback-IP напрямую |
| 8 | Endpoint-уровневый статус: «нет связи с релеем» против «peer офлайн» | §11 E2b | зависит от 5 | статусная строка различает недоступный релей и недоступного пира |
| 9 | Capability-спеки на восстановление соединения и выбор транспорта | §11 E6 | нет | change-предложение создано и заархивировано в `openspec/specs/`; требования сверены с текущим поведением |
| 10 | Durable outbox + dedup по `message_id` | §11 D4 | только вместе, отдельной задачей | повторная отправка после перезапуска не дублирует доставленное |
| 11 | `PathEvent::Closed` логирует `last_stats`; `Connection::closed()` не теряет структуру | §11 E3 | нет | диагностика закрытия пути структурна |
| 12 | Бюджет `MAX_INBOUND_SESSIONS` возвращается при завершении сессии | §11 E4 | нет | пермит освобождается на shutdown сессии, а не живёт до конца процесса |
| 13 | `refresh_selected_path` учитывает path-события до публикации `Connected` | §11 E5 | нет | путь, выбранный до `Connected`, не теряется |

Пункты 5 и 6 **не переносятся из ветки как код**: там схема `relays.toml` версии 1 (`user_relays`, `disabled_built_ins`, `selected`) и модель «один закреплённый релей», а в стволе — набор релеев и версия 2. Схемы взаимно отвергаются, поэтому взята идея, а реализация пишется заново. Подробнее — §13.

Остальные уточнения из §11 сохраняются как есть:

- **C1, D1, D3, D4, E2, E2b, E3, E4, E5** — формулировки выше.
- **E6** — **уточнено:** живые спеки `openspec/specs/*` новому поведению **не противоречат**. Единственные два упоминания retry/reconnect в `nonblocking-direct-path-upgrade/spec.md` (строки 39 и 72) ограничены сценарием апгрейда пути: «не показывать reconnect при смене пути» и «не вводить retry **исключительно ради ожидания прямого пути**». Реализация добавляет retry для восстановления соединения, а не для ожидания прямого пути, и при смене пути не переподключается — оба требования выполняются. Реальный пробел другой: **нет capability-спеки на восстановление соединения и на выбор транспорта**, хотя это теперь наблюдаемое поведение продукта. Формальный путь по дисциплине OpenSpec — создать новое change-предложение (recovery + transport selection) и заархивировать его в спеки; архивный non-goal «no automatic retry» не переписывается, так как архив — историческая запись.

---

## 12. Решения и находки после обновления AGENTS.md

Правила в `AGENTS.md` были обновлены по ходу работы. Ниже — решения, принятые под новые правила, и открытые вопросы. Записано здесь, потому что решение должно жить в репозитории, а не в чате.

### 12.1 Ужесточение конфигурации релеев: сделано

По обновлённым правилам `relays.toml` — **internal surface** («rejected rather than migrated when its version does not match»), а не promised surface. Поэтому ужесточение правомерно и sign-off не требует, но правило «bumping the stored version when the document shape changes» обязывает поднять версию. Сделано:

- `RELAYS_FILE_VERSION` 1 → 2;
- документ требует все поля явно (`version`, `built_in_version`, `relays`, и в каждой записи `url`, `source`, `enabled`); отсутствие поля — ошибка, а не подстановка значения, потому что подставленный `enabled = true` **вернул бы релей, который пользователь выключил**;
- URL проверяется при загрузке и при вводе; ошибка называет файл и значение;
- версия, отличная от текущей, отвергается (не мигрируется);
- `relay_urls_from_servers` больше не пропускает негодный URL, а возвращает ошибку;
- пустой набор включённых релеев в режиме, которому нужны релеи, — ошибка старта, а не подмена на встроенную карту Iroh;
- смена конфигурации релеев, оставляющая ноль включённых релеев, отвергается **в единственном чокпоинте** (`SessionRuntime::apply_relay_change`) до записи на диск, и та же проверка даёт понятное сообщение при смене режима (`missing_relay_message`).

Следствие для локальной машины: `~/.config/rathole/relays.toml` от предыдущей сборки (схема с `selected`/`selection_attempted`) теперь **жёстко ломает запуск**. Лечится удалением файла: при следующем старте будет записан набор из комплекта. **Решение владельца: файл удалён.** Проверено: `RATHOLE_STORAGE_PROFILE=dev cargo run -- relays` печатает набор из комплекта, помечает его как «shipped defaults (not yet stored)» и файл не создаёт — команда остаётся read-only; набор запишется при первом запуске TUI.

### 12.2 Justfile: fail-fast

Добавлен `set shell := ["bash", "-euo", "pipefail", "-c"]` — требование правил к shell-контенту. Раньше `dev` мог продолжить работу после неудачного `cargo build` или `codesign`.

### 12.3 Находка безопасности: инъекция терминальных escape-последовательностей (не закрыта)

Правило: «Render untrusted text as text: message bodies, contact names, relay URLs, and peer-supplied error strings must never reach the terminal as control sequences».

Факт: ratatui не фильтрует управляющие символы. Проверено в коде:

- `src/tui/components/chat.rs:261` — `Line::from(message.body.as_str())`, тело сообщения **приходит от пира**;
- `src/tui/components/footer.rs:24` — статусная строка принимает строки, собранные из ошибок транспорта;
- `src/tui/components/details.rs` — `last_dial_error` (добавлено в этом заходе) и `relay.url` (пользовательский ввод, добавлено в этом заходе).

Тело сообщения с `ESC` может стереть экран, переопределить заголовок окна или подделать содержимое TUI. Это **не регрессия** — тела сообщений рендерились так и раньше, — но новые поверхности (`last_dial_error`, `relay.url`, статусы с текстом ошибок) расширили атакуемую площадь, и правило прямо называет все эти поверхности.

Предлагаемое структурное исправление (один чокпоинт вместо дисциплины на каждом сайте): newtype `SafeTerminalText` в `src/tui/model.rs` с единственным конструктором, который вырезает управляющие символы; поля `MessageView.body`, `RelayView.url`, `ContactRecovery::last_dial_error` и статус меняют тип на него. Тогда «забыл санитизировать» становится ошибкой компиляции. Точки входа ограничены: `TuiData::from_configuration` и `TuiApp::apply_command`.

**Решение владельца: в backlog.** Находка записана, исправление не делалось. До исправления тело сообщения или строка ошибки с управляющими символами может влиять на терминал.

### 12.3a Прочее из security-разбора (backlog)

- `SessionRuntime::rebuild_transport` при неудачном закрытии предыдущего endpoint пишет только `transport_rebuild_previous_shutdown_failed` в лог, а пользователь видит успешную смену режима. По правилу об environmental failures это должно всплывать наружу, а не оставаться в логе. Оценка: утечка ресурса, не потеря данных.

### 12.4 Что проверено и находок не дало

- **Log injection:** записи пишутся через `serde_json::to_vec` (`src/logging.rs:241`), управляющие символы экранируются; тела сообщений в лог не попадают вовсе (только `body_bytes`).
- **Path traversal:** путь конфигурации — фиксированный data dir плюс фиксированное имя файла; пользовательских компонентов пути нет.
- **Валидация на границах:** peer ID, размер сообщения, версия протокола, версия и схема документа релеев, URL релея — проверяются на входе.
- **Секреты:** в репозитории и в индексе git ключевого материала нет; dev-ключ лежит вне репозитория.

### 12.5 Гейты

Канонические команды из `.github/workflows/pr-check.yml` (они же в `AGENTS.md`):

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
```

Все три проходят на момент записи.

---

## 13. Разбор фичевых веток

Ветки-предшественники разобраны против ствола `feat/deep-refactoring` (`b855ec5`). Вывод: ствол — это синтез, а не одна из веток. Он уже содержит работу `feat/peer-session-delivery-exchange` (blob `src/network/chat/delivery.rs` и `src/network/chat/iroh_stream.rs` совпадают байт-в-байт с `8168016`) и транспортную часть `feature/relay-management`, поверх которых добавлены восстановление связи, три режима транспорта и `rebind`.

| Ветка | SHA | Содержимое | Вердикт |
|---|---|---|---|
| `feat/deep-refactoring` | `b855ec5` | восстановление, режимы, релеи, docs | ствол |
| `origin/feat/document-core-rustdoc` | `574c662` | 43 файла, только комментарии | перенести пофайлово, ветку удалить |
| `origin/feat/peer-session-delivery-exchange` | `8168016` | обмен доставкой | уже в стволе, ветку удалить |
| `feature/relay-management` | `8ab42fd` | менеджер релеев, проверка задержек, спеки | не мержить; две идеи — в беклог, ветку удалить |
| `origin/feature/base-tui-layout` | `19909c3` | базовая раскладка TUI | влита в `origin/main` |
| `origin/feat/iroh-endpoint-id-contacts` | `41346e1` | контакты по EndpointId | влита в `origin/main` |
| `origin/feat/dev-file-identity` | `664a201` | dev-профиль хранилища | влита в `origin/main` |

**Почему `feature/relay-management` не мержится.** Ветка хранит один закреплённый релей и схему `relays.toml` версии 1 (`user_relays`, `disabled_built_ins`, `selected`), а ствол — набор релеев и схему версии 2 (`relays`). Схемы взаимно отвергаются: документ одной версии для другой — ошибка загрузки, миграции нет по решению из §12.1. Дополнительно ветка знает только `auto` и `relay-only`, а восстановление строит на другой архитектуре (`transport_generation`), которой в стволе нет. Идеи, которые оттуда берутся, перечислены в беклоге §11.

**Правило удаления ref.** Ref удаляется только при `git merge-base --is-ancestor <ref> origin/main`. Ветка с уникальной работой перед удалением помечается тегом `archive/<branch>`, чтобы история осталась доступной в этом репозитории.

**Выполнено.** Три влитые ветки удалены без тегов (их содержимое есть в `origin/main`). Документация `document-core-rustdoc` (`574c662`) перенесена тремя коммитами — `c3eaaa2` (20 файлов дословно), `8b699be` (файлы, изменившиеся в рефакторинге), `61bfe7c` (переписанные контракты application/transport/TUI); у ветки уникального кода не осталось, поэтому тег не ставился, а SHA сохранён здесь. `peer-session-delivery-exchange` (`8168016`) и `relay-management` (`8ab42fd`) сохранены тегами `archive/…` и удалены. Остались `feat/deep-refactoring` и `main`.

**Что ещё не проверено на сети.** Двухмашинный чек-лист из `docs/diagnostics.md` («Recovery events») не выполнялся: восстановление после смены Wi-Fi, после sleep/wake, одновременный холодный старт и смена режима на живой сессии остаются непроверенными на реальном транспорте. Всё проверенное — статические тесты и один процесс.

---

## 14. Инцидент 2026-09-28: выбранный relay-путь не пропускал данные

### Факты (из двух JSONL-логов, `rathole-7eb096be…` и `rathole-1e35dbff…`)

Сценарий владельца: два локальных пира, один погашен `ctrl+c`, затем поднят снова; пиры соединились, но остались на relay, сообщения падали в `timed out`, через некоторое время переключились на direct.

- Первая сессия (до `ctrl+c`): клиентом соединения был пир A, direct появился через **2.4 с**, четыре сообщения доставлены за 14–21 мс.
- После рестарта A: соединение **установлено по relay `euc1-1`, `rtt ~117 ms`**, оба пира `Connected`. Пир A закрыл своё дублирующее исходящее (клиентское) соединение через ~0.2 с через `start_draining` → `superseded connection` (`session.rs`).
- Сообщение записано в поток на relay-пути в 16:55:00.267, у получателя первый `inbound_stream_accepted` для этого потока — только в 16:55:34.485: **34.2 с**, при этом кадр и reset пришли в одну миллисекунду. Локальный дедлайн 30 с сработал раньше → `timed_out`.
- Direct зафиксирован на обоих пирах в 16:55:34.7 — **через 39.9 с** после соединения.
- Пир B получил 12 входящих QUIC-handshake с `authentication failed` в 16:54:59.94–16:55:03.95 без какой-либо идентификации пира.
- Пир A всё это время крутил ретраи dial к контакту `7dee966a…` с `No addressing information available`; к этой работе отношения не имеет.

### Что установлено и что нет

Установлено: relay-путь был `selected`, счётчики B→A совпадали точно (`udp_rx 6126/5` у A = `udp_tx 6126/5` у B), но данные A→B не шли 34 с, а после появления direct всё, что накопилось, вышло пачкой. Это противоречит формулировке в `src/network/chat/README.md` («relay-backed connection is immediately usable…»), но не противоречит спеке `nonblocking-direct-path-upgrade`: она требует не ждать direct, а не гарантирует пропускную способность relay.

Не установлено: где именно потеря — в iroh 1.0.3 (relay-клиент, multipath), на публичном релее (rate limiting) или в нашем коде. Причина: приложение не подключало `tracing`, поэтому все `iroh::_events::*` (`path`, `qnt`, `conn`, `relay`) отбрасывались, а `incoming_connection_failed` не содержал адреса.

### Решения

| # | Решение | Статус |
|---|---|---|
| 1 | Писать трассу iroh в отдельный файл `<лог>.trace.log`; фильтр по умолчанию `iroh::_events=debug,iroh=info,iroh_relay=warn,noq=warn`, переопределение — `RATHOLE_TRACE_FILTER`; в `incoming_connection_failed`/`connection_rejected` добавлен `remote_addr` | **сделано** (`src/tracing_log.rs`) |
| 2 | Обновить iroh 1.0.3 → 1.2.0: в 1.1.0 появилось предупреждение релея о rate limiting (#4455) и фикс ответа на priority-сообщения при relay-реконнекте (#4444), в 1.2.0 — noq 1.3.0 | **сделано** |
| 3 | Не закрывать непредпочтительное соединение сразу: удерживать его до `STANDBY_CONNECTION_HOLD = 60 s` как кандидата для hole punching (только в режиме, где план транспортов содержит и relay, и direct IP). iroh инициирует NAT-traversal только с клиентской стороны соединения, поэтому сейчас сторона, закрывшая своё исходящее, не может панчить вообще | **сделано** |
| 4 | Исправить формулировку в `src/network/chat/README.md`: выбранный relay — это готовность к допуску сообщения, а не гарантия доставки | **сделано** |

### Порядок и состояние

Шаги: `Fix 1 + Fix 4` → `Fix 2` → `Fix 3`; после каждого шага — приёмка на двух пирах по сценарию выше.

`Fix 1 + Fix 4` (сделано) → baseline-приёмка на 1.0.3 **пропущена по решению владельца** (выбран вариант «сразу апгрейд») → `Fix 2` (сделано: iroh 1.2.0, noq/noq-proto 1.3.0, iroh-base/iroh-relay 1.2.0, iroh-dns 1.3.0; правок кода не потребовалось) → `Fix 3` (сделано) → приёмка на двух пирах.

Следствие пропуска baseline: сравнение «до/после апгрейда» на 1.0.3 отсутствует, поэтому первопричина 34-секундной блокировки relay-пути остаётся недоказанной. Если понадобится, baseline воспроизводится откатом `iroh = "1.2.0"` → `"1.0.3"` в `Cargo.toml` и `cargo update -p iroh --precise 1.0.3`.

**Покрытие Fix 3 тестами.** Предикат удержания (`should_hold_standby`) покрыт юнит-тестом по всем режимам и видам пути. Проводка «удержать → отпустить» покрыта интеграционным тестом, который включает тестовый override `set_force_standby_retention`: тестовый endpoint не имеет relay-пути, поэтому продакшн-предикат на loopback не удерживает ничего и без override эта ветка кода осталась бы непроверенной. Отдельный тест проверяет, что режим без relay (`direct-only`) не удерживает кандидата никогда. Не покрыто автоматически: реальное удержание при relay-основном пути и то, что iroh действительно запускает QNT-раунд с удержанного соединения — это проверяется только приёмкой на двух пирах и трассой.

Приёмка считается неуспешной, если в трассе нет ни одного `iroh::_events::qnt::init`, хотя direct так и не поднялся: молчание трассы при таймауте — это тоже результат, который надо объяснить, а не проигнорировать.

Гейты: после `Fix 1 + Fix 4` — 215 тестов библиотеки + 1 интеграционный; после `Fix 2` — те же 215+1 без правок кода; после `Fix 3` — 218+1. `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` проходят на всех трёх состояниях.
