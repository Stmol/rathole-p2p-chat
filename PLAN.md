# Rathole alpha → надёжный транспорт: анализ и план работ

> Ревью, OpenSpec и контрольные прогоны собраны в §19. Диагностика брандмауэра macOS и исправления Direct only находятся в §18. Обновление Iroh и исходная карта стабилизации находятся в §17. Разделы 0–16 сохраняют историю предыдущих решений и прогонов.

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

---

## 15. План фиксов по второму инциденту (19:45–19:48, повтор на iroh 1.2.0)

**Статус: код и документация реализованы (шаги A–E), приёмка на двух пирах (пункты 6.5/6.6 openspec-изменения) пройдена 28.09 в 23:30–23:33 и признана неуспешной: пункт 6.5 (первое сообщение после рестарта доставлено) не выполнен, поведение приёмки разобрано в разделе 16.** Реализовано субагентом с чистым контекстом по этому плану; гейты проверены владельцем сессии независимо: `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` — 223 теста библиотеки + 1 интеграционный. Документация, openspec-изменение `primary-follows-transport-selection` и CHANGELOG сделаны отдельно.

Отклонения от плана при реализации (осознанные):

- `candidate_hold(plan, primary_path, candidate_grace, standby_hold)` принимает окна параметрами, а не читает константы: конфигурация — единственный источник значений, а в тестах оба окна имеют разные значения.
- Причина `primary_path_lost` в `peer_connection_promoted` не эмитится: при потере пути по плану сессия переходит в `Disconnected` и ретраит (пункт D), а не повышает кандидата, которого транспорт не выбрал. Реальные причины — `path_selected` и `primary_closed`.
- `hold_kind` пишется только в `peer_connection_standby`; истечение grace-окна рапортуется существующей причиной `hold_expired`.
- `previous_connection_id` пишется как detail-поле, отдельного слота в `LogFields` для него нет.

Добавлено сверх плана (проверка риска «повышение в момент гонки»): тест `a_stable_selection_never_promotes_a_candidate` — на здоровой паре с одновременным dial'ом правило повышения не должно срабатывать ни разу; лишнее повышение видно по счётчику удержаний (каждое повышение отправляет прежний primary в кандидаты). Тест прогнан 25 раз подряд без падений, поэтому защита по возрасту primary не добавлялась; остаточный риск (окно между attach и выбором транспорта) зафиксирован как маловероятный и самокорректирующийся.

Покрытие: юнит-тесты на `candidate_hold` (3 режима × 4 вида пути × оба окна), на правило повышения (включая несогласованный снимок «больше одного выбранного») и на порог потери пути; интеграционные — удержание/освобождение с grace, повышение при закрытии primary (через `#[cfg(test)]`-хук `drop_primary_for_test`, который закрывает соединение реальным путём iroh), принудительный `Reconnect` при живом primary, отсутствие ложного повышения на стабильной паре. Не покрыто автоматически: реальный перенос выбора транспорта на кандидата и срабатывание порога потери — только приёмка с трассой.

### Вход

Вход: три JSONL-лога и три файла трассы (пир A `f371d2b3bed2…`, два запуска: 19:45:45–19:46:23 и 19:46:27–19:47:17; пир B `2c947b8c1222…`, один запуск 19:45:47–19:48:18). Сценарий: оба пира в `auto`, затем `ctrl+c` на A и повторный запуск.

### Основание

- **F1. Релей-линки нестабильны.** 11 событий `iroh::socket::transports::relay::actor — "Lost connection to relay server: Ping timeout"` за две минуты (B: 19:46:07, :26, :47, :56, 19:47:06, :23, :42; A-запуск-1: 19:46:06; A-запуск-2: 19:46:47, 19:47:05, :06). Домашний релей флапает `euc1-1 → use1-1 → aps1-1 → use1-1 → euc1-1`. Rate-limit-предупреждений нет. Стойло 14.1 с (кадр B записан 19:45:56.319, получен A 19:46:10.44) целиком лежит внутри обрыва `euc1-1`, зафиксированного обоими пирами в 19:46:06.99/07.01 с переподключением через 211 мс.
- **F2. После рестарта сессия B залипла на мёртвом соединении на 51 секунду.** A выходит в 19:46:22.183. У B нет `peer_connection_lost` и нет смены состояния до самого shutdown: `Connection::closed()` не сработал, relay-путь продолжал помечаться `Available` (19:46:40.940, rtt 2506 мс). За это время B закрыл первый реконнект A (19:46:31.760) — гейт удержания счёл primary «уже direct» по устаревшему на 9.5 с снимку, — а второй реконнект (19:46:51.417) удержал кандидатом, но primary остался прежним. При этом iroh в 19:46:51.416 **уже выбрал** новое соединение: `path::selected(network_path=Relay(use1-1))`, а путь зомби переведён в `Backup`. Выбор транспорта разошёлся с выбором приложения.
- **F3. После рестарта QNT-кандидаты устарели.** У A новые адреса (`public:29361`, локальный порт `65143`), но B пробовал адреса первого запуска `{local-1:52373, local-2:52373, public:29541}`. У A `remote_candidates: {}` в обоих раундах. Direct после рестарта собраться не мог. Адреса заменены метками, номера портов сохранены.

Технический факт, на котором держится план (проверено по исходникам iroh 1.2.0): `Path::is_selected()` — это проекция **выбора транспорта на уровне пира** на конкретное соединение (`src/socket/remote_map/remote_state.rs:648-680` `select_path`/`apply_selected_path`; `path_watcher.rs:411`). При переключении передачи данных на другое соединение у прежнего все пути становятся `Backup`, и `is_selected()` возвращает `false`. При демоушене прежнее соединение **не** публикует `PathEvent` (событие эмитится только при получении выбора), поэтому одного `path_events()` недостаточно — нужен периодический пересмотр.

### A. Кандидат вместо немедленного drain

`src/network/chat/session.rs`: `hold_connection` + `should_hold_standby`.

Сейчас при `selected == DirectIp` кандидат закрывается сразу, хотя снимок пути может принадлежать мёртвому соединению. Станет — одна чистая функция решения вместо двух:

```rust
fn candidate_hold(plan: TransportPlan, primary_path: SelectedPathKind) -> Option<Duration>
// None                                  → не удерживать (нет relay или нет direct IP)
// Some(CANDIDATE_GRACE)                 → primary сообщает direct: короткий грейс
// Some(STANDBY_CONNECTION_HOLD)         → primary не direct: полное окно
```

Ранний выпуск по «primary стал direct» остаётся, но **не применяется к кандидатам младше `CANDIDATE_GRACE`**: иначе устаревший снимок снова выкинет соединение до того, как транспорт его выберет. Для этого в `ConnectionSlot` добавляется момент создания кандидата.

### B. Primary следует выбору транспорта

`src/network/chat/session.rs`: `attach_connection`, `refresh_selected_path` → `on_path_changed`.

Правило: **если у primary нет выбранного пути, а у одного из кандидатов он есть — сделать primary кандидата**, прежний primary отправить в `hold_connection`.

- триггеры: (1) `PathChanged` от любого соединения сессии — сейчас гвард `should_apply_path_refresh` игнорирует всё, кроме primary; (2) тик здоровья из пункта D как страховка, потому что событие на выбранном соединении может опередить нашу подписку, а демоушен прежнего события не даёт;
- лог `peer_connection_promoted { connection_id, previous_connection_id, direction, reason }`, `reason ∈ {path_selected, primary_closed, primary_path_lost}`;
- внешние состояния и `connected_since` не меняются, диагностика пути обновляется существующим путём, активная доставка не отменяется (учёт уже идёт по `connection_id`);
- ожидание из исходников iroh: выбранный путь принадлежит **одному** соединению на пира. Если кандидатов с выбором больше одного — `warn` и выбор первого, без тихой подстановки.

### C. Повышение кандидата при закрытии primary

`connection_closed`: если primary закрылся, а в `standby` есть живое соединение — повысить его (`reason: primary_closed`) вместо публикации `Disconnected` и планирования dial. Новый handshake не нужен.

### D. Тик здоровья и детект потери пути

`run()`: ветка `select!` с периодом `SESSION_HEALTH_TICK`. Состояние актора: `last_selected_path_at: Instant`, обновляется при attach и всякий раз, когда **любое** соединение сессии (primary или кандидат) имеет выбранный путь.

На тике: (1) выбранный путь есть у не-primary → повысить (B); (2) иначе если `now - last_selected_path_at > PRIMARY_PATH_LOST_AFTER` → соединение потеряно: закрыть primary, отменить активную доставку, опубликовать `Disconnected`, запланировать редиал существующим `DialPlan`, записать `session_path_lost { since_ms, reason: no_selected_path }`.

Это закрывает дыру: наш dial запускается только при `primary.is_none()`, поэтому мёртвое-но-незакрытое соединение блокирует восстановление навсегда.

### E. Явный «Reconnect» при живом primary

`SessionControl::StartOutboundDial` сейчас no-op при `primary.is_some()`. Станет: закрыть текущий primary, сбросить backoff, дозвониться немедленно. Детерминированный ручной выход, если автоматика не сработала.

### F. Устаревшие QNT-кандидаты (F3) — вне кода приложения

Набор кандидатов формирует iroh из адресов, объявленных пиром на соединении; приложение на него не влияет. Делаем: фиксируем паттерн в `docs/diagnostics.md` (сравнивать `remote_candidates` в `qnt::init` с текущими `direct_addrs` пира) и выносим upstream-issue отдельным пунктом. Не делаем: подсказки адресов при dial (`EndpointAddr::with_ip_addr`) — после рестарта адрес устаревает, а upstream #3602 показывает, что цепляние за «лучший адрес» само замедляет соединение.

### G. Стенд

Прогонять сценарий рестарта в `just run-direct` (или со своим релеем) в дополнение к `auto`: оба пира за одним NAT, публичные релеи n0 для разработки и здесь только мешают.

### Константы и конфигурация

Новые в `src/network/chat/mod.rs` + поля `ChatTransportConfig` (тесты укорачивают, как `dial_timeout`/`retry`):

| Константа | Prod | Test | Смысл |
|---|---|---|---|
| `CANDIDATE_GRACE` | 10 s | 100 ms | минимальное удержание кандидата при direct-primary и минимальный возраст для раннего выпуска |
| `STANDBY_CONNECTION_HOLD` | 60 s | 100 ms | существующая; теперь только для не-direct primary |
| `SESSION_HEALTH_TICK` | 2 s | 50 ms | период пересмотра выбора пути и потери |
| `PRIMARY_PATH_LOST_AFTER` | 15 s | 200 ms | нет выбранного пути ни у одного соединения → потеря |

### Диагностика

| Событие | Поля |
|---|---|
| `peer_connection_promoted` | `connection_id`, `previous_connection_id`, `direction`, `reason` |
| `session_path_lost` | `since_ms`, `reason` |
| `peer_connection_standby` | добавляется `hold_kind` (`grace` / `hold`) рядом с `hold_ms` |
| `peer_connection_standby_released` | причины без изменений, добавляется `grace_expired` |

### Тесты

Юнит: `candidate_hold` по трём режимам × четырём видам пути × обоим окнам; правило повышения и обработка «больше одного выбранного»; правило потери `session_path_is_lost(now, last_selected_at, threshold)`.

Интеграционные: обновить `a_non_preferred_connection_is_retained_and_then_released` под новые окна; сохранить `a_direct_only_session_does_not_retain_a_candidate`; новый — при удержанном кандидате закрыть primary через узкий `#[cfg(test)]`-хук `SessionControl::DropPrimaryForTest` (инжектит то же событие, что придёт от iroh) и убедиться, что сессия повышает кандидата, остаётся `Connected` и следующее сообщение доставляется; новый — принудительный `Reconnect` при живом primary закрывает его и делает новую попытку.

Известный пробел покрытия (фиксируется здесь): «транспорт переключил выбор на кандидата» и «нет выбранного пути 15 с» на loopback не воспроизводятся и подтверждаются только приёмкой с трассой.

### Документация

`src/network/chat/README.md` (primary следует выбору транспорта, грейс и окно), `docs/diagnostics.md` (новые события, паттерн «Ping timeout → стойло relay-пути», паттерн устаревших QNT-кандидатов), `docs/architecture.md` (шаг 5/6), новое openspec-изменение с дельтой к `nonblocking-direct-path-upgrade`, `CHANGELOG.md`, этот раздел.

### Порядок и вне области

Порядок: A → B+C → D → E → документация и openspec → приёмка на двух пирах (`direct-only` и `auto`) с записью результата сюда. Гейты на каждом шаге: `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features`, `openspec validate --all --strict --no-interactive`.

Шаги A–E и документация выполнены; `openspec validate --all --strict --no-interactive` — 4/4 (два активных изменения и две спеки). Осталась приёмка на двух пирах.

Вне области: лечение нестабильности публичных релеев (F1), устаревшие QNT-кандидаты (F3, апстрим), presence/ping-кадры, автоматический ре-send сообщений, durable outbox, подсказки адресов при dial.

### Риски

Лишнее соединение до `CANDIDATE_GRACE` в `auto` при одновременном dial'е на уже прямом пути — принято как цена, верхняя граница 10 с. Тик каждые 2 с на сессию будит актор — для alpha приемлемо, значение в конфиге. Ложная потеря пути: правило срабатывает только когда выбранного пути нет ни у одного соединения дольше 15 с; ошибка в сторону лишнего редиала, а не тихого зависания. Повышение под активной доставкой безопасно: учёт идёт по `connection_id`, доставка не отменяется.

## 16. Третий инцидент (прогон приёмки 20:30–23:33 UTC 28.09): анализ и план

**Статус: пункты 1–4 реализованы, гейты зелёные, приёмка на двух пирах не выполнена.** Реализовано субагентом с чистым контекстом по этому плану; при разборе его диффа найдены и исправлены два отклонения (см. «Реализация» в конце раздела). Код не коммитился.

Для разбора использованы четыре JSONL-лога и четыре файла трассы. Пиру A `2c947b8c1222…` соответствуют `…233030` (20:30:31–20:31:21 UTC) и `…233138` (20:31:39–20:33:30). Пиру B `f371d2b3bed2…` соответствуют `…233135` (20:31:36–20:32:16) и `…233220` (20:32:21–20:33:27). A поднят первым, B перезапущен дважды, оба в `auto`, оба за одним NAT (подсети `local-1` и `local-2`, общий адрес `public`). Лог первого запуска B в набор не попал.

Итог по доставке: **шесть отправленных сообщений, одно доставлено (через 10.5 с, чек не вернулся, отправитель увидел `failed`), пять не дошли.** Порядок сообщений внутри одного соединения не нарушался ни разу — сериализация доставки его сохраняет; наблюдаемое «1 из 2» — это потеря, а не перестановка.

| Время (UTC) | Что произошло |
|---|---|
| 20:30:40.668 | A: dial B успешен, путь relay `euc1-1`, rtt 156 мс, `lost_packets: 5` уже на attach |
| 20:30:49.145 | A пишет сообщение `c30c1582` в relay-путь; до B не доходит |
| 20:30:56.205 | A: `Lost connection to relay server: Ping timeout`, домашний релей `euc1-1 → use1-1` |
| 20:30:57.456 | B дозвонился до A; у A уже есть primary, соединение удержано кандидатом (`hold 60 s`) |
| 20:31:00.999 | A ставит второе сообщение в очередь; `message_delivery_started` только в 20:31:10.709 (`queue_wait_ms 9710`) — очередь ждёт завершения первого |
| 20:31:10.708 | A: QUIC потерял соединение (`reason TimedOut`) через 21.6 с; кандидат повышен (`reason primary_closed`), но он тоже relay |
| 20:31:43.4 | A: dial B успешен (`euc1-1`, rtt 769 мс); B: входящее принято, `Connected` |
| 20:31:47.585 | A пишет `743c716c`; до B не доходит |
| 20:31:50.253 | B пишет `6ee3d31c`; A получает его **в 20:32:00.809** (10.5 с) и пишет чек |
| 20:32:00.8 | чек A до B не доходит; B помечает `6ee3d31c` как `failed` в 20:32:16.890, хотя A сообщение получил |
| 20:32:34.626 / 20:32:53.576 | A: `conn::incoming` от B; оба раза рукопожатие оборвано (`incoming_connection_failed: aborted by peer … during the handshake`) |
| 20:32:53.589 / .701 | A: собственный dial истёк (10 с) — и через 112 мс A принял входящее от B и показал `Connected` |
| 20:32:53.7 – 20:33:27.7 | Оба пира `Connected` 34 с на relay-пути, по которому не проходит ни один кадр: `425e401d` (A) и `0025e13e` (B) потеряны, оба приложения остаются зелёными до выхода |

### Основание

- **F1. Среда: релейный транспорт непригоден.** На запуск приходится 2–8 событий `Lost connection to relay server: Ping timeout` (233138 — 8, 233220 — 5, 233030 — 3, 233135 — 2); домашний релей флапает `euc1-1 → use1-1 → aps1-1`. QUIC-соединение живёт поверх релейного пути: пока клиент релея переподключается, кадры не идут, и соединение умирает по `TimedOut` (233030: кадр записан 20:30:49.145, соединение потеряно 20:31:10.708). Для сравнения прогон 22:45 на прежнем коде: 7 ping timeout за запуск и 3 из 6 сообщений доставлены. Среда не изменилась — она остаётся на границе работоспособности; разница в выборке мала.
- **F2. Среда: direct-путь не появился ни в одном из четырёх прогонов.** QNT-раунды идут каждые 5–8 с и кандидаты обмениваются (`qnt::init` с `remote_candidates`), но ни одного `path::open` с `Direct` нет. В инциденте 22:45 direct собирался на ~40-й секунде, а прогоны здесь длятся 30–90 с. Дополнительно: iroh запускает traversal только на клиентской стороне соединения — после 20:32:53.7 A является принимающей стороной, и у A `qnt::init` больше не появляется вовсе.
- **F3. Наш дефект: 10-секундный таймаут dial обрывает рукопожатие, которое вот-вот завершится.** `CONNECTION_DIAL_TIMEOUT = 10 s` (не наш, из `3cd083f`), но именно он даёт три `incoming_connection_failed: "aborted by peer: … closed during the handshake"` (20:30:34.995, 20:32:34.626, 20:32:53.593) и пару «таймаут 20:32:53.589 → входящее принято 20:32:53.701». Аборт убивает у собеседника уже поднимающееся соединение, а состояние считается локально — отсюда жалоба «один клиент Connected, второй переключается на Not connected». Это не регрессия, но именно то, что видно как новое расхождение статусов.
- **F4. Наш дефект: правило потери пути не сработало ни разу.** `session_path_lost` отсутствует во всех четырёх логах. Причина: `connection_has_selected_path()` (через `Path::is_selected()`) продолжает возвращать `true` на чёрной дыре — iroh считает релейный путь выбранным и `Available`, хотя кадры не доходят (`lost_packets: 0`, rtt 118 мс в снимке 20:33:01). Порог 15 с ловит только «выбранного пути нет вообще», а не «путь есть, данных нет».
- **F5. Наш дефект: очередь стоит за застрявшим сообщением и пишет следующее в то же мёртвое соединение.** `start_next_if_possible` запускает ровно одну доставку; `queue_wait_ms 9710` в 233030 — прямое измерение. Верхняя граница ожидания — `DELIVERY_TIMEOUT = 30 s`, после которого следующее сообщение уходит в тот же путь.
- **F6. Предсуществующее: `failed` и `Connected` не значат того, что значат.** Отправитель помечает `failed` сообщение, которое собеседник получил и показал (233138: приём 20:32:00.809, чек потерян, у B `failed` через 26.6 с), а `Connected` держится 34 с при полностью мёртвом пути (20:32:53.7–20:33:27.7).

### Почему «стало хуже»

Потеря сообщений объясняется F1, а не новым кодом: сериализация очереди, 10-секундный dial и 30-секундная доставка были и раньше; наша правка не добавляет пути, по которому сообщение может пропасть. Но правка не адресует эту среду и делает отказ менее заметным: сессия дольше остаётся `Connected`, кандидат держится до 60 с, а сообщения уходят в мёртвый путь до 30 с молча. Симптом «один Connected, второй Not connected» объясняется F3–F4, а не удержанием соединений.

### План (не реализован)

1. **Dial-таймаут не должен убивать живое рукопожатие.** Увеличить `CONNECTION_DIAL_TIMEOUT` до 25–30 с (при необходимости — отдельное значение для relay-only пути, где rtt 120–770 мс и рукопожатие идёт 6–10 с), и после истечения попытки не публиковать «Not connected», пока запланирован ретрай. Инвариант: локальный таймаут не абортит handshake, который завершается.
2. **Наблюдать здоровье релея.** `Endpoint::home_relay_status()` — публичный `Watcher<Vec<RelayStatus>>` с `is_connected()` и `last_error()` (iroh 1.2.0, `src/endpoint.rs:1400`, `RelayStatus` там же). Пока домашний релей не подключён/флапает — не показывать зелёный `Connected`, помечать путь деградированным и после восстановления релея инициировать редиал, не дожидаясь 15 с / 30 с. Новых зависимостей не требует.
3. **Детект чёрной дыры по счётчикам транспорта.** `Connection::stats()` (`src/endpoint/connection.rs:1032`) уже читается в `path_diagnostics`; во время активной доставки следить за тем, что `udp_tx_bytes` растёт, а подтверждённый приём стоит → быстрый отказ доставки, закрытие соединения и редиал. Это же чинит F4: потеря пути перестаёт зависеть от `is_selected`, который на чёрной дыре остаётся `true`.
4. **Не переиспользовать соединение после провала.** После `failed`/неизвестного исхода закрывать соединение, в котором застряла доставка, и поднимать новое перед следующим сообщением; ограничить ожидание в очереди, чтобы одно сообщение не блокировало остальные на 30 с.
5. **Честные статусы.** Отдельный исход «не подтверждено» вместо `failed`, когда кадр записан, а чек не получен (это доменное решение и правка UI, требует отдельного согласования), и запрет показывать `Connected` при мёртвом пути (следствие пунктов 2–3).
6. **Стенд.** Приёмку гонять со своим релеем или в `just run-direct`: с публичными релеев n0 из этой сети канал рвётся 2–8 раз за запуск, и ни один сценарий доставки на нём не проверяется. Прогон — не короче 3 минут, иначе QNT не успевает собрать direct (в 22:45 ему понадобилось ~40 с).

### Вне области

Лечение нестабильности публичных релеев (F1), неудача NAT-traversal между подсетями `local-1` и `local-2` (F2), ping/pong-кадры протокола (изменение обещанной поверхности, версия v1), автоматический ре-send.

### Риски

Пункт 1 удлиняет обнаружение недоступного пира (до 25–30 с на попытку) — компенсируется пунктами 2–3, которые дают отказ по факту, а не по таймауту. Пункт 3 может ошибочно посчитать здоровый, но медленный путь мёртвым: порог обязан быть заведомо выше максимального rtt и ниже `DELIVERY_TIMEOUT`, а решение — покрыто юнит-тестом на подставных счётчиках.

### Реализация (пункты 1–4)

Сделано: `RELAY_CONNECTION_DIAL_TIMEOUT` (30 с prod / 200 мс test) и выбор бюджета одной чистой функцией `dial_timeout_for(relay_transports_enabled, config)`; `PATH_STALL_AFTER` (10 с / 200 мс), чистый предикат `path_is_stalled`, базовый снимок счётчиков при старте доставки, проверка на тике здоровья; новая ошибка `DeliveryError::PathStalled`; одна общая рутина `retire_connection` / `retire_primary` на три причины (нет выбранного пути, стопор пути, неизвестный исход доставки); классификация `unknown_delivery_outcome` по вариантам ошибки; новое правило очереди (сообщение ждёт подключения, пока ретрай запланирован); новый модуль `src/network/chat/relay_health.rs` с `RelayHealth`, свёрткой отчёта и задачей-наблюдателем за `Endpoint::home_relay_status()`. Новые события: `session_path_stalled`, `peer_connection_retired`, `relay_health_changed`, `relay_health_watch_stopped`. Тестов: 231 (было 223), из них два новых интеграционных — стопор пути с доставкой следующего сообщения на новом соединении и отсутствие ложного стопора на здоровой паре.

Отклонения от плана, два по итогам разбора диффа:

1. **Порог по потерянным пакетам убран из приговора.** В плане было «растёт отправка, нет приёма либо растут потери». В тех же логах на соединениях, которые успешно доставили сообщение, зафиксированы `lost_packets: 4–5` (например, `connection_dial_succeeded` с `lost_packets: 5` и доставка в 20:32:00 на пути с `lost_packets: 4`). Порог в 3 потери выбивал бы рабочие пути на том самом релее, ради которого детектор и делается. Приговор теперь опирается только на байтовые счётчики: за окно отправлено, а принято ноль. Рост потерь остаётся в диагностике, но ничего не решает.
2. **Наблюдение за релеем ничего не переигрывает.** В плане было «после восстановления релея инициировать редиал». От этого отказались: домашний релей флапает каждые 7–15 с, и редиал на каждый переход дал бы чехарду соединений без доказательства, что выбранный путь сломан. Восстановление идёт по факту (пункты 3 и 4), а здоровье релея пишется в лог как диагностика и попадает в запись о стопоре. Это отклонение зафиксировано в openspec-дельте как требование «переход состояния релея сам по себе не ретирует соединение».

Найдено и исправлено при разборе диффа (не отклонение, а дефект реализации):

3. **Пустой отчёт о релее принимался за «релеев нет».** `home_relay_status()` возвращает пустой список до того, как iroh выберет домашний релей (в логах это ~3 с после `transport_bound`), а наблюдатель в первой версии публиковал `disabled` и завершался — то есть в режиме `auto` здоровье релея не попадало бы в лог никогда. Теперь «релеев нет» определяется по конфигурации транспорта (`relay_transports_enabled`), а пустой отчёт на релееспособном эндпоинте не публикуется: наблюдатель продолжает ждать. Покрыто юнит-тестом.

Изменение, заметное пользователю, и оно осознанное: сообщение, отправленное в момент переподключения, больше не падает сразу с «not connected», а ждёт соединения и доставляется; если соединения не будет, оно завершится по своему 30-секундному дедлайну как `timed out`. Это требование вынесено в openspec-дельту отдельным пунктом.

Покрытие и остаточный риск (зафиксировано в коде и в openspec-задаче 5.3): реальную чёрную дыру на loopback не воспроизвести — производственный путь чтения счётчиков покрыт только юнит-тестами предиката, интеграционный тест использует `#[cfg(test)]`-хук. Асимметричный путь, который роняет только наши пакеты, по счётчикам не детектируется (приём растёт) и доходит до дедлайна — там его ретирует правило неизвестного исхода. Приёмка с трассой остаётся единственным сквозным доказательством.

Сделано сверх плана: одна общая рутина ретирации вместо трёх мест и починена утечка в прежнем `handle_primary_path_lost` (прерванный поток не уменьшал `active_outbound`, из-за чего дренируемое соединение не закрывалось).

Документы: новое openspec-изменение `session-recovery-hardening` (предложение, дельта требований, задачи), обновлены `src/network/chat/README.md`, `docs/architecture.md`, `docs/diagnostics.md`, `CHANGELOG.md`. Гейты: `cargo fmt --all -- --check` — чисто, `cargo clippy --locked --all-targets --all-features -- -D warnings` — чисто, `cargo test --locked --all-targets --all-features` — 231 + 1 интеграционный, зелёные; `openspec validate --all --strict --no-interactive` — 5/5.

## 17. Стабилизация двустороннего чата, 2026-12-30

### Исходная картина и границы

Ветка `feat/deep-refactoring`, HEAD `28eea5f` плюс существующие незакоммиченные правки §15–16, включая `relay_health.rs` и две активные дельты OpenSpec. Это исходная версия для сравнения. Rust 1.97.1, MSRV 1.91. В исходном lock-файле Iroh 1.2.0, noq 1.3.0, Tokio 1.53.0. Cargo видит совместимый Iroh 1.7.0. Внешний путь проходит через Tailscale с Exit Node по данным владельца. Сеть и VPN оставляем без изменений. Для испытаний используем отдельные локальные dev-профили и синтетические сообщения.

По отчётам §14–16 выбранный relay оставался без полезного трафика 34 с, direct появлялся через 2,4–40 с или вовсе не появлялся, в последнем прогоне получено 1 из 6 сообщений и потерян ответ на него. Точное место потери не установлено. Уже реализованы ограниченные повторы dial, удержание кандидата, продвижение при потере primary, 30-секундный бюджет relay-dial, детектор остановки передачи и наблюдение за домашним релеем. В тестовой сборке endpoint использует явный loopback-маршрут и отключает релей. Проверки этой сборки не доказывают работу discovery, публичного релея и TUI.

### Карта проверок и гипотез

| Приоритет | Что проверяем | Как отличить дефект и проверить исправление |
|---|---|---|
| P0 | Библиотеки и реальный путь | Сохранить исходный бинарник, обновить совместимые зависимости, проверить API Iroh и сборку. Сопоставить парные JSONL и trace в auto, direct-only, relay-only. Разделять поиск адреса, handshake, выбор пути, получение текста и чек. |
| P0 | За relay-dial и DNS может скрываться отсутствие локального обнаружения | Проверить с двумя обычными клиентами по одним ID, без тестовых адресов. При необходимости использовать штатный механизм обнаружения Iroh с учётом приватности. Проверить перезапуск клиента и повторный обмен в обе стороны. |
| P0 | Счётчики разных путей и прогресс в начале окна могут исказить вывод о зависании | Проверить смену path ID, отсутствие пути, приём в начале и последующую остановку, обычный медленный ответ. Подтвердить по реальным счётчикам при контролируемой потере связи. |
| P0 | Очередь, потеря чека, закрытие primary, повторное подключение | Проверить границы дедлайна, завершение каждого принятого сообщения ровно один раз, отсутствие повторной отправки и возможность следующей доставки после обрыва. Отдельно проверить одновременный набор соединения. |
| P1 | Статусы приложения | Проверить, что оператор может вызвать реализованный Reconnect при зависшем соединении, отличить отсутствие подтверждения от отказа и увидеть ошибку. Не менять обещанные интерфейсы. |
| P1 | Безопасность отображения и эксплуатации | Перепроверить §12.3 на актуальном Ratatui, закрыть подтверждённые риски на границе вывода. Проверить обработку ошибок перестройки endpoint, отсутствие секретов и тел сообщений в диагностике. |

Оркестратор ведёт зависимости, живые прогоны, сверку с документацией, ревью и повторную проверку. Astra Medium ведут отдельные участки в цикле воспроизведения, исправления и регрессии. Каждую гипотезу закрываем наблюдаемым результатом или фиксируем конкретное ограничение стенда. Измеряем задержку до чека отдельно от транспортного RTT, не выводим наличие связи из одного `Connected`. Длительный прогон от трёх минут, холодный старт, остановка одного клиента, первый обмен после возврата и несколько последовательных сообщений. Не повторяем отправку с неизвестным результатом. Оставляем CBOR v1, контакты, CLI, переменные окружения и пользовательские данные без изменений. В конце сверяем форматирование, Clippy, полный набор тестов и активные спецификации.

### Решения по результатам воспроизведения

- На Iroh 1.7.0 за 35 с два обычных клиента в `direct-only` по пять раз получили `No addressing information available`. В `endpoint/presets.rs` пресет N0DisableRelay отключает релей, у PkarrPublisher в `address_lookup/pkarr.rs` по умолчанию стоит фильтр `relay_only`. Другого источника адреса у двух чистых профилей нет. Добавляем официальное расширение n0 `iroh-mdns-address-lookup` в явно выбранном режиме direct-only. Ограничиваем объявления локальными адресами. Публичный ID и локальный порт становятся видимы в multicast-сегменте. Нужна явная пометка в TUI и в документации. Обычный auto и relay-only не должны начинать рассылку в LAN. Не включаем публикацию IP на публичном сервере. Discovery не заменяет проверку ID соединения и allowlist.
- Прерывание локального релея дало позднее получение текста после `PathStalled`. Неизвестный исход отображаем как отсутствие подтверждения. При перестройке транспорта сохраняем уже принятый буфер, закрываем ресурсы и при ошибке фоновой задачи.
- На локальном релеe с задержкой одного направления 150 мс первый текст при одновременном наборе теряется в 4 из 4 прогонов. Получатель закрывает второе соединение как `superseded`, пока отправитель уже использует его для первого сообщения. В однорежимном транспорте оставляем одно такое соединение для завершения входящего обмена на время имеющегося grace. Оно не становится NAT-кандидатом, новые исходящие открываем только на primary. Проверяем тем же стендом без ожидания перед первой отправкой.
- В контрольном прогоне `lan-debug12` подписанных клиентов mDNS дал верные адреса. На 22,53 с `net.cfil.sock_list` для UDP одного клиента показывает по 21 600 байт в обоих направлениях между `pending_first` и `pending_last` при `pass_offset = 0`. У Iroh нет события приёма. Это локализует конкретную задержку до системного фильтра macOS. Принадлежность фильтра и причина ожидания не установлены. Сетевые политики оставляем как есть. В явно выбранном direct-only сохраняем запрет на использование релеев, показываем подсказку о возможности выбрать Auto у обоих участников и проверяем переход через меню живых клиентов.
- При ревью найдено окно между проверкой контакта после handshake и регистрацией входящей сессии. Решение о допуске должно выполняться под блокировкой реестра, чтобы завершившееся удаление не оставляло новую сессию. Разделяем истечение бюджета dial и ошибки транспорта по типу. При ответе неизвестному контакту ограничиваем время записи и регистрируем фактический исход.
- `crash-1` с внезапным завершением B без QUIC close выявил потерю 1 из 18 текстов. На A отправка началась в 8156 мс, повторное аутентифицированное подключение B принято в 8260 мс, но осталось в резерве до 20036 мс. Перед открытием исходящей сессии ждём транспортное подтверждение QUIC HANDSHAKE_DONE в пределах прежнего бюджета. Оно не подтверждает доступ к приложению. После первой пары встречных подключений новый входящий handshake от того же разрешённого ID заменяет прежнюю пару, даже если на старом соединении по-прежнему выбран путь. Старые соединения не должны воскресать при последующем продвижении. Проверяем оба порядка ID, штатную остановку, аварию и сообщения сразу после возврата.
- Первое исправление дало 64/64 при аварии одного собеседника. При поочерёдной аварии B и A результат 19/20. У вернувшегося B была только исходящая связь, и новый входящий от A ошибочно участвовал в первоначальном выборе. Различаем перекрывающиеся попытки и новый набор по локальному порядку событий endpoint. Фиксируем начало входящей попытки до аутентификации, используем это наблюдение только после проверки ID и допуска. Если попытка началась после присоединения текущего primary, она заменяет его. Если попытки пересеклись, сохраняем детерминированный выбор по ID. Проверяем оба порядка аварий.
- После 40/40 при чередовании аварий на стенде с релеем выявлена обратная гонка. В прогоне `610b650d` набор A начался на 12,595 с, во время недоступности B. Оба уже имели новое соединение на 24,443 с. Старая попытка впервые дошла до нового B и завершилась на 27,623 с. B выбрал её, A оставил её на grace, через 10 с оба потеряли связь на 467 мс. Локальный запуск dial не говорит о начале handshake на другом конце. Учитываем на исходящей стороне момент завершения TLS до ожидания HANDSHAKE_DONE, чтобы различать позднюю установку связи и простую задержку подтверждения. Проверка с заблокированным поиском адреса, последующим обменом после grace и контролем обоих журналов состояний.

### Что исправлено и как перепроверено

| Область | Наблюдение и результат |
|---|---|
| Библиотеки | Cargo при обновлении выбрал 315 пакетов с учётом Rust 1.91. Итоговый граф включает Iroh и noq 1.7.0, Tokio 1.55.1, keyring 4.2.0, arboard 3.7.0, n0 mDNS 0.6.1. Сверены исходники из lock-файла, [релизы Iroh](https://github.com/n0-computer/iroh/releases), [mDNS и фильтр адресов](https://docs.rs/iroh-mdns-address-lookup/latest/iroh_mdns_address_lookup/) и [подтверждение QUIC](https://www.rfc-editor.org/rfc/rfc9001.html#section-4.1.2). Сборка и проверки выполнены на macOS с Rust 1.97.1. Отдельных прогонов под 1.91, Linux, Windows и полного аудита RustSec не было. |
| Запуск и обнаружение | Обычная точка входа транспорта теперь передаёт штатные релейные адреса. Настроенный пустой набор по-прежнему отклоняется в режимах с релеем. В direct-only обнаружение через mDNS даёт адреса новых профилей. Публикуются только частные или link-local IPv4 и link-local IPv6, исключены публичные IP, CGNAT, IPv6 ULA и URL релеев. Объявление видно в локальном multicast-сегменте. Auto и relay-only не запускают mDNS. |
| Соединения | Первая отправка при встречном наборе защищена входящим grace. Прежняя пара после аварии не возвращается через резерв. Отложенный исходящий вызов учитывается с момента установления TLS, до ожидания подтверждения QUIC. Тест `delayed_dial_and_peer_redial_agree_after_inbound_grace` воспроизвёл переход в `NotConnected` в одном режиме транспорта. Теперь после grace обе стороны остаются подключены с одной попыткой каждая. Первая версия правки отбрасывала входящее соединение при позднем исходящем и нарушала тест удержания. Итоговая версия в Auto оставляет это входящее соединение кандидатом по обычному правилу. |
| Повторные попытки | Удаление контакта во время dial оставляло доступными 7 из 8 разрешений, ручной Reconnect мог запустить второй dial, поздняя ошибка затирала успешное входящее подключение. Актор владеет единственной попыткой или таймером. При остановке освобождается разрешение, запрос использует текущую попытку, при наличии primary её ошибка остаётся в журнале. Покрыто тестами с заблокированным получением адреса. |
| Зависание и доставка | Базовая точка счётчиков снимается до запуска отправки. Отслеживается именно соединение активной отправки, в том числе после смены primary. Нельзя сравнивать байты разных путей. Прогресс, отсутствие передачи, смена или исчезновение пути и сброс счётчика начинают новое окно. Порог 10 с проверяется раз в 2 с. При асимметричной потере с входящим трафиком действует общий дедлайн 30 с с момента допуска. Ошибка старого обмена не закрывает новый primary. Повторно текст не отправляется. |
| TUI | Доступен Reconnect на живом соединении. Утерянный или неверный ответ даёт `Unconfirmed`, явный отказ остаётся отказом. При переполнении или закрытии канала сохранён черновик, снята блокировка повторной отправки. Набор следующего текста во время допуска предыдущего сохраняется. Прошли проверки на TestBackend, включая управляющие символы OSC 52, ESC и BEL. |
| Смена режима, доступ, завершение | При пересоздании endpoint старый принятый буфер дочитывается. Ошибка фоновой задачи раньше оставляла endpoint открытым, а ошибка остановки сессии удалённого контакта оставляла запись в памяти. Оба теста сначала упали, затем прошли. Проверка допуска и регистрация сессии синхронизированы с удалением. Ресурсы освобождаются и ошибки сообщаются даже при сбое одного из этапов. Время ответа неизвестному контакту ограничено. |

### Измерения на обычных клиентах

Два отдельных процесса TUI под псевдотерминалами на одном Mac с изолированными временными dev-профилями. Пары знали только публичные ID друг друга. Управление клавишами, двусторонние серии, остановка B через Ctrl+C либо принудительное завершение только тестового процесса, возврат с тем же профилем. В аварийных сценариях затем останавливался и возвращался A. Новые отправки начинались при `Connected` на обоих клиентах. В окне отключения отправка не имитировалась. Проверены совпадение наборов ID при допуске, применении входящего текста в TUI и окончательном статусе, уникальность и реальные чеки. Время в таблице от `message_delivery_started` до `receipt_received` на одном монотонном таймере. Оно не включает ожидание соединения, очередь до старта обмена или реакцию пользователя.

| Прогон | Подтверждено | Медиана / p95 / максимум, мс | Что видно в журналах |
|---|---:|---:|---|
| `final-auto`, 199,92 с | 52/52 | 326 / 344 / 373 | Все отправки через релей. Холодный старт пары 3,64 с, возврат после остановки B на 12,28 с. `late_dial` и `peer_redial` без повторного разрыва. У A, B и B2 соответственно 8, 2 и 3 события `qnt::init`. Резерв был у обоих клиентов. |
| `final-relay`, 36,35 с | 20/20 | 152,5 / 159 / 168 | Только релей, без попыток NAT traversal. После перезапуска и истечения grace обмен продолжился. |
| `crash-upper-final-alternate` | 20/20 | 330,5 / 334 / 335 | После двух аварий от `connection_authorized` до `peer_redial` на живой стороне 0 и 0 мс. Один новый клиент ждал локального Connected 11,186 с. |
| `crash-lower-final-alternate` | 20/20 | 329,5 / 333 / 333 | Обратный порядок ID. Продвижения через 0 и 1 мс. В обоих аварийных прогонах до каждого продвижения не было промежуточного `peer_session_state_changed` из Connected, первый текст в обе стороны принят. |
| `switch-final` | 18/18 | 327 / 356 / 356 | Два direct-only dial истекли примерно через 10 с, по одному на клиента. На 13,54 с у обоих выбран Auto через меню, на 16,67 с оба подключены. Проверен и последующий перезапуск. Автоматического нарушения режима direct-only нет. |

В этих пяти итоговых прогонах получены 130 уникальных отправок с чеками без повторов внутри каждой пары. Отдельно до последних исправлений гонок, на исходном Iroh 1.2.0 и после обновления до 1.7.0, по 16/16 в коротком Auto с медианами 320 и 109,5 мс. Пути отличались, вывод об ускорении за счёт обновления не делаем. В длительном `cycle2-auto` подтверждены 52/52, из них 46 через релей и 6 через direct IP. В `stable-relay` за 196,81 с подтверждены 52/52 с медианой 152 мс и p95 184 мс. В двух успешных `lan-debug` и `lan-debug5` по 16/16 через direct IP без standby, медиана 1 мс, максимум 2 мс. Другие попытки direct-only не смогли установить соединение даже за 26–45 с. До аварийного теста на старой версии и при намеренном отключении релея наблюдались потери. Историческая остановка на 34 с при выбранном пути в штатных длительных прогонах не повторилась.

### Контролируемый отказ релея

В отдельном временном стенде два экземпляра транспорта работали с настоящим локальным `iroh-relay` 1.7.0 в RelayOnly. В копии адаптера указан адрес тестового релея и отключён внешний поиск адресов. Таймеры и код сессии штатные. Стенд позволяет задержать TCP, выключить релей непосредственно во время обмена, затем запустить его и перезапустить peer. Это проверка транспорта без TUI.

- После исходных 4/4 потерь первого сообщения проверено 8/8 успешных стартов с задержкой одного направления 150 мс. На итоговой версии `6057e5e9` первый чек через 609 мс. В `1c1b2cbb` 3/3 с обменом после истечения grace. Остановка `e7326db2` заняла около 125 мс, активная и ожидающая отправки завершены с `ShutDown`.
- `706db397` за 184,06 с дал 71 отправку, 70 приёмов и 70 чеков. Один текст при выключенном релее не дошёл. Зафиксировано 50 переходов здоровья релея. Рост счётчиков 620 байт на передачу и 0 на приём, `PathStalled` через 10,769 с, следующий чек через 17,352 с от обрыва. После возврата B события `peer_redial` на 23,120 с и `late_dial` на 23,131 с дали одинаковый выбор пары. После смены 64/64, включая 60 после grace, без лишнего отключения. Прогон предшествовал последней корректировке удержания кандидата Auto. В RelayOnly обе реализации применяют входящий grace.
- На точной итоговой версии `b427d0f2` релей отключён между приёмом текста и чеком. Пять приёмов, четыре чека, без дублей. `PathStalled` через 11,782 с, следующий чек на другом соединении через 16,324 с от отправки. В более раннем `011cebfb` текст пришёл уже после завершения ожидания. Эти разные исходы обосновывают `Unconfirmed` и запрет повтора.

### Границы результата и оставшиеся риски

- Рабочий режим по умолчанию — Auto. Публичные релейные узлы n0 остаются инфраструктурой для разработки и тестов. При полном отключении релея без прямого маршрута одновременная доступность собеседников не гарантирована. Истории, очереди на диске и автоматического повтора нет. Обмен с двумя физическими машинами за разными NAT, сон и пробуждение и длительное переключение сетей на этом стенде не проверены.
- Tailscale, Exit Node, системные фильтры, firewall и пользовательские профили не менялись. В `lan-debug12` счётчики прочитаны по [структуре XNU](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/net/content_filter.h). Для direct-only остаётся зависимость от локального multicast и прохождения UDP. Передача самого ID не гарантирует обнаружение собеседника за пределами LAN. В `final-auto` зафиксировано восемь `incoming_connection_failed` с `authentication failed` на IP. В noq-proto 1.7.0 это отказ при обработке начального пакета до получения удостоверенного ID. Отнести эти пакеты к конкретному собеседнику нельзя. Существующая релейная сессия продолжала доставку.
- Порядок событий handshake известен только локально. Он не доказывает перезапуск удалённого процесса. При дальнейшем анализе сопоставлять сообщения по ID, соединения только внутри одного времени жизни. На стенде значение Iroh `stable_id` повторялось после закрытия соединения.
- Для подписи отдельных копий применена существующая `Apple Development`. На этой машине использовался эквивалент `APPLE_CODESIGN_IDENTITY="Apple Development" just dev` с отдельными временными HOME. У 354 файлов JSONL и trace проверено отсутствие префикса синтетических текстов. Ключей dev-профилей в каталоге результатов нет. Диагностика содержит сетевые адреса и публичные ID, её не публиковать без очистки.
- Локальные свидетельства в игнорируемом `target/stabilization/`: `pair.py`, каталоги по именам прогонов, `*.out`, `late-before-single.log`, `late-repeat-1.log` … `late-repeat-5.log`, `final.log`. Для релея в `relay-lab/fixture/logs/` файлы `rathole-<id>.audit.json`, парные JSONL и trace. После очистки target остаются выводы и воспроизводимые регрессионные тесты в исходниках.
- Исходно 231 модульный тест и один интеграционный. Итоговые 254 и один интеграционный прошли пять раз подряд и в контрольном запуске. Пройдены форматирование и Clippy из `docs/development.md`, пять объектов строгой проверки OpenSpec и `git diff --check`. CBOR v1, формат контактов, CLI и набор переменных окружения сохранены. Изменения OpenSpec не архивировались.

## 18. Direct only и Application Firewall macOS, 2026-12-31

Продолжаем §17 на том же Mac с включённым Tailscale и Exit Node. Проверяем владельца фильтра, решение по конкретному процессу, повторяемость на неизменном файле и поведение после настоящей пересборки. Системные разрешения и сетевые настройки не изменяем.

- У владельца единственного активного `com.apple.content-filter` unit 2 и PID 712, это `/usr/libexec/ApplicationFirewall/socketfilterfw`. Вне песочницы `--getglobalstate` даёт 1, внутри ошибочно даёт 0. `--getappblocked` сам по себе даёт permitted даже для отсутствующего пути. Решение проверяем по Unified Log, прохождению UDP и фактическим чекам.
- В `lan-debug12` для PID 78321 в 23:22:40,793 MSK брандмауэр обработал входящий поток, в 23:22:40,904 поставил его в очередь без обработки. Затем по 21 600 байт оставались в очередях при нулевом пропуске. Вопреки предположению §17 о подписи всех копий, журнал показывает для этой попытки идентификатор линкера `rathole-411f8d3df54a8fee`. mDNS передал правильные адреса. Ожидание затронуло и позже подписанный `rathole-late` с ID `org.rathole.rathole.dev`.
- Запрос для бинарника тестов был выдан в 23:07:50. Следующие запросы для `rathole-lan` и `rathole-final` появились только в 02:32:57 и 02:39:11. В 02:39:13 зафиксированы Allowing и возобновление потоков. После этого в 02:50:39 тот же `rathole-late` получил известное решение allow по идентификатору подписи. У обоих клиентов очереди освобождены, первое подключение заняло 1,27 с. Первый прогон и ещё пять повторов с перезапуском дали 96/96 через direct IP.
- Решение для разработки на macOS. Объединить подписанную сборку `just dev` и `just run-direct`, с постоянным путём отдельно от перезаписываемого Cargo файла. Подписывать и проверять до запуска, сохранять разные профили хранения. Проверка среды первой сборки показала, что `APPLE_CODESIGN_IDENTITY` уже настроена. Сохраняем её и прежний default Rathole Local Development, исключаем автоматический выбор чужого сертификата. Не запускать неподписанный файл при ошибке. Не менять `cargo run`, `just run`, `just run-relay`, настройки брандмауэра или политику маршрутов. В деталях контакта при сбое Direct only на Mac напомнить о запросе разрешения без утверждения причины конкретной ошибки. Проверить на свежей сборке, после повторной компиляции и в продолжительном двустороннем обмене.
- В `alf-just-pair2` ALF разрешил трафик. Совпали 18/18 чеков, но после рестарта A и B выбрали разные исходящие соединения. По истечении grace обе стороны потеряли primary с разницей 9 мс. Локальный порядок установления исходящего TLS ошибочно дал `late_dial` при перекрытии. Удаляем это правило. При встречном наборе только меньший EndpointId закрывает дубликат по таймеру или при прямом маршруте. Больший оставляет один второй канал для приёма до решения собеседника и может продолжить работу на нём при закрытии основного. Свежий входящий после присоединения primary по-прежнему заменяет прежнюю пару, старое соединение не может вернуться. Проверить оба порядка, в том числе отправку после grace, отсутствие лишнего перехода Disconnected, перезапуски и остановку релея.
- При ревью найдено и воспроизведено ещё одно окно. Если в момент закрытия primary уже отправлен текст, задача обмена может сообщить об ошибке раньше наблюдателя соединения. Тест `closing_primary_during_an_exchange_preserves_the_other_dial` получил `PeerNotConnected` на следующей отправке. При подтверждённом закрытии используем один обработчик независимо от порядка событий, удерживаем ссылку на соединение до обработки. Сам текст с неизвестным результатом не повторяем.
- При двух поочерёдных аварийных перезапусках в обоих порядках ID (`crash-{upper,lower}-verified-alf-alternate`) дошли все 40 сообщений. Однако в каждом прогоне после второй смены порта Iroh временно не показывал выбранный путь. В первом B2 принял текст и чек на 16 654 мс, сам закрыл соединение на 20 026 мс из-за `session_path_lost`. Меняем проверку. Отсчитывать 15 с с последнего выбранного пути или прогресса декодированных кадров QUIC на текущем primary, включая подтверждения keepalive. Новый primary начинает со своих счётчиков. Сырые UDP-байты считаются в noq до декодирования и для этого непригодны. Не подменять `unknown` адресом и не выводить Delivered из транспортного ACK. Перепроверить на простое, при обмене и при настоящем обрыве.

### 18.1. Проверка причин и результата

- Снимок `netstat -anv -f system` и `sysctl net.cfil.active_count` повторно подтвердил единственного владельца фильтра. LuLu загружен, но в его настройках фильтрация выключена. В исследуемом потоке очередь принадлежала Apple Application Firewall. После запроса тестового бинарника в журнале есть `Not prompting user until existing response received`. Событие Allowing произошло до начала этого этапа работ, автор ответа неизвестен. Мы не меняли разрешения. Отдельные самые ранние попытки без однозначного соответствия PID и времени не приписываем фильтру. [Поведение при ожидании разрешения по документации Apple](https://support.apple.com/en-sg/guide/mac-help/mh34041/27/mac/27).
- Для рабочей подписи у `rathole-late` после Allowing журнал ALF показал найденное решение по идентификатору и вердикт 1. В выборке `lan-debug-alf-a` по обе стороны `pending_first == pending_last`, пропуск открыт. В отличие от §17, на тех же маршрутах пошли входящие датаграммы. На двух новых сборках с разными CDHash (`4cd0333e…`, `4e43b1d4…`) прошли 18/18 и 52/52 сообщений. При заведомо отсутствующем сертификате и при `-` сборка для запуска завершилась ошибкой, SHA-256 предыдущего подписанного файла не изменился. Первое разрешение может по-прежнему потребоваться. [Порядок диагностики](docs/diagnostics.md#macos-incoming-connection-prompts).
- Сценарий `overlapping_dials_wait_for_the_peer_to_release_the_duplicate` до исправления получил `ApplicationClosed` с причиной `draining complete`, затем прошёл. Вторая регрессия с закрытием во время отправки прошла пять раз подряд. Локальные свидетельства в `target/stabilization/overlap-before.log`, `overlap-after.log`, `close-race-before-1.log`, `close-race-after-*.log`. У большего ID возможен один длительно открытый резерв, если сторонний клиент не закрывает ни одно соединение. Он ограничен по количеству и освобождается при смене пары, ручном переподключении, выбраковке и завершении сессии.
- В `PathLiveness` проверяются приращения ACK, PATH_ACK, STREAM и PING именно текущего primary. При назначении нового основного соединения, включая продвижение из резерва, снимок берётся заново. Тест `path_loss_requires_both_missing_selection_and_no_primary_progress` проверяет рост каждого счётчика, повтор одинаковой выборки, границу и отсутствие прогресса. Ветка no-selection не использует udp_rx. Проверка зависания выбранного маршрута, дедлайн и подтверждение доставки не изменялись.

Семь парных прогонов клиента с CDHash `905bec66…` на одном Mac с отдельными временными профилями, реальными PTY и mDNS. У обоих клиентов Direct only. В период с 03:08:45 до проверки в 03:12 MSK журнал для `target/debug/signed/rathole` дал 36 из 36 известных решений allow, ноль записей постановки в очередь. Число решений по потокам не равно числу сообщений.

| Прогон в `target/stabilization/` | Чеки | Дополнительная проверка |
|---|---:|---|
| `alf-just-steady-live` | 144/144 | 205,06 с через реальные `just dev` и `just run-direct`, перезапуск, 183 с последующего обмена. Профиль dev у обоих, временные HOME, только codesign видел обычный HOME для доступа к сертификату. |
| `live-alf-delay-{0,1,3}` | 54/54 | Запуски одновременно и с интервалом 1 и 3 с, остановка и повторный запуск второго клиента. |
| `crash-{upper,lower}-live-alf-alternate` | 56/56 | Принудительное завершение сначала одного, затем второго клиента, оба порядка ID. После второго запуска ещё 55 с обмена без ложного разрыва. |
| `crash-upper-idleloss-live-alternate` | 24/24 | У B2 после смены порта два чека при неизвестном пути на 5 207 и 30 221 мс. Пережили 25 с простоя. После полной остановки A2 разрыв обнаружен за 16,90 с. После запуска A3 пара снова готова через 0,55 с. |

У всех 278 отправок совпали множества ID при постановке, отправке кадра, приёме, выдаче чека и отображении Delivered. Нет дублей, внеплановых переходов Disconnected и релейных путей. На 251 записи отправки путь указан как direct_ip, на 27 как unknown. Медиана от старта доставки до получения чека 1 мс, p95 и максимум 2 мс с миллисекундной точностью. Это локальные замеры после подключения. Они не характеризуют пинг между двумя компьютерами.

### 18.2. Контроль остальных режимов и границы результата

- В сравнительных прогонах того же этапа `fixed-relay-only` дал 18/18 по релею, медиана 114 мс, p95 175 мс. В `fixed-auto` оба клиента дважды получили таймаут готовности релея и `No addressing information available`. Готовность пары через 30,02 с, затем 18/18 по direct_ip. Причина задержки внешнего сервиса не установлена. Сведения о Tailscale и Exit Node сохранены как условия опыта. Их влияние на внешние маршруты этим опытом не исключается.
- Локальный стенд отключения релея с `PathLiveness`, файлы `target/stabilization/relay-lab/fixture/logs/rathole-<id>.*`. За 184,55 с в `926eb62cf79b10d92cf088a15d4389bc` 71 отправка, 71 приём, 70 чеков. Один текст принят спустя 17,84 с без чека. После grace 60/60 на одной паре без лишних разрывов. В `4c2af3a0ccbeb80d30b5b710fd388cc6` при полной остановке релея 5 отправок, 4 приёма, 4 чека. Один текст не поступил до завершения процессов. В обоих случаях PathStalled и ни одного автоматического повтора. Отображение Unconfirmed проверено тестами приложения и TUI отдельно от стенда.
- На одном Mac нельзя подтвердить прохождение multicast между физическими устройствами, доступность UDP на иной LAN, поведение другой политики macOS или доступность чужого релея. Режим Direct only сохраняет запрет релеев. Без общего доступного адреса и проходящего UDP соединение невозможно. В v1 невозможна гарантированная доставка при обрыве после записи без риска дубликата.

### 18.3. Повтор после ревью

- Убрана двойная отправка уведомления `AcceptLoopStopped` при ошибке приёма. Повторная компиляция и подпись дали CDHash `4733ee9f…` с прежним идентификатором. В `alf-just-steady-reviewed` совпали 116/116 чеков. В `crash-lower-idleloss-confirm-alternate` совпали 24/24. После 25 с простоя обмен продолжился, при остановке процесса потеря обнаружена через 15,73 с, после запуска соединение восстановлено через 1,53 с.
- Итого на двух сборках с новой проверкой живости 9 сценариев, 418 уникальных сообщений в обе стороны, 418 приёмов и 418 чеков. Медиана 1 мс, p95 2 мс, максимум 3 мс. По журналу отправки 388 direct_ip и 30 unknown. Переходы Disconnected сопоставлены с явными остановками процессов, две записи `session_path_lost` после настоящей потери собеседника. После 03:08:45 ALF для подписанного пути дал 48 из 48 разрешающих решений без очереди и запросов. Это одна уже разрешённая подпись на одном Mac.
- Стенд релея на финальной версии. В `f66bbf4bf291805572ad83b73264bf76` первый чек за 453 мс. В `06b3c9896ed46db0a155b84deee2cbd2` подтверждены 3/3 без лишних разрывов. В `071c23bfbcd232c95d385bc2aec78070` получены 5 текстов и 4 чека, PathStalled через 11,784 с, следующий чек через 18,340 с от начала прерванной отправки. Дублей нет.
- Зелёные `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, `cargo test --locked --all-targets --all-features` (256 модульных и один интеграционный тест, три полных прогона и контроль после ревью), OpenSpec strict 5/5, `git diff --check`. В 811 JSONL и trace нет префиксов синтетических сообщений, в каталоге испытаний нет device.key. Логи содержат публичные идентификаторы и адреса. Кэш компиляции отдельного стенда очищен, журналы и проверенный клиент оставлены локально.
- Для повторения на Mac с настроенным сертификатом использовать `RATHOLE_IROH_PATH_MODE=direct-only just dev` для dev-профиля или `just run-direct` для обычного. У raw Cargo и тестовых исполняемых файлов своя подпись. Пользовательские профили, политика брандмауэра, Tailscale, Exit Node, CBOR v1, формат контактов, CLI и состав переменных окружения сохранены.

## 19. OpenSpec и ревью стабилизации, 2026-12-31

Все изменения проходят через [проектный процесс OpenSpec](docs/development.md#openspec-workflow). Для уже написанного к моменту этого требования кода сверили реализацию, тесты и дельты `standby-connection-hold`, `primary-follows-transport-selection` и `session-recovery-hardening`. В последнем восстановили недостающее описание проектных решений по реализации. Это ретроспективная сверка. До новых правок открыли `refresh-openspec-workflow` для инструментов и `complete-chat-stabilization` для дополнительного покрытия §17–18 и исправлений ревью. Продуктовые изменения синхронизируются с основными спецификациями. Для обновления инструментов указан `skip_specs`.

### 19.1. Caveman-review

Номера строк относятся к снимку до исправлений. Исправления внесены после ревью.

- `src/tui/app.rs:L894-905` — Поздний `SendRejected` склеивал два текста. Разделены редакторы, `Ctrl+R` в режиме ввода переключает черновики без отправки.
- `src/tui/app.rs:L242-247,440-447` — Навигация во время `pending_send` стирала предпросмотр. Отправленный на проверку текст доступен только для чтения.
- `src/tui/app.rs:L946-949` — После `RelaysReplaced` меню могло выполнить действие, обратное надписи. Обновление закрывает меню.
- `src/tui/mod.rs:L176-186,205`, `src/application/chat_session.rs:L884-900` — Введённый URL с учётными данными мог уйти в диагностику до проверки. Значения исключены из событий редактирования, включая `ui_effect_dropped`.
- `src/network/chat/session.rs:L879-897,1199` — Закрытый primary мог получить новую отправку или освободить живой резерв. Перед обоими действиями обрабатывается известное закрытие с сохранением срока ещё не начатой отправки.
- `src/network/chat/session.rs:L1339` — Закрытие старого соединения сдвигало повторный набор. Расписание меняется только при потере primary.
- `src/network/chat/session.rs:L1556-1565` — При A → B → A между замерами учитывалось время на прежнем пути. Событие выбора пути сбрасывает окно наблюдения.
- `src/network/chat/tests.rs:L1915` — Освобождённый `stable_id` мог использоваться повторно. Проверка различает соединения по `HandshakeOrder`.
- `src/network/chat/transport.rs:L377-379,831-845` — Автоматический запуск принудительно переподключал уже принятое входящее соединение. Сессия создаётся только при отсутствии существующей.
- `src/network/chat/relay_health.rs:L169-177,205` — Повторное чтение после `updated()` и объединение обновлений скрывали краткий обрыв. Наблюдатель обрабатывает один снимок и сохраняет накопленную историю переходов.
- `Justfile:L19,36,53-55` — Настройка Cargo `build.target` могла привести к запуску старого файла. Сборка и выбор артефакта используют один явный host target.

При вводе и чтении настроек проверяются все адреса, включая отключённые релеи. До передачи в Iroh проверяются схема HTTP(S) или WS(S), наличие хоста, отсутствие учётных данных, query и fragment. Это важно и при включённом trace, где библиотека может вывести исходный адрес при нормализации. Ошибка разбора TOML не воспроизводит строку с секретом. Несовместимые адреса в существующем `relays.toml` нужно исправить до запуска. Протокол v1, контакты, CLI и переменные окружения сохранены.

### 19.2. Контроль после исправлений

- OpenSpec 2.5.0 установлен в локальном `target` для проверки и генерации. Глобальный CLI 1.14.1 не заменяли. Проверены семь общих навыков Codex и Cursor и относительные ссылки Claude Code. Повторный запуск обновления с `--dry-run` не предлагает изменений.
- Под `CARGO_BUILD_TARGET=wasm32-unknown-unknown` проверены фактический запуск и `codesign --verify --strict` для Mach-O arm64. В `target/stabilization/alf-just-steady-openspec` подтверждены 116/116, в `crash-upper-idleloss-openspec-alternate` ещё 24/24. Все 140 уникальных ID совпали при постановке, приёме, получении чека и отображении Delivered. На старте 137 direct_ip и три unknown. Медиана до чека 1 мс, p95 и максимум 2 мс. После 25 с простоя связь сохранилась. После принудительной остановки потеря обнаружена через 15,94 с, после запуска восстановление за 0,44 с.
- Локальный стенд релея, префиксы журналов в `target/stabilization/relay-lab/fixture/logs`. Холодный старт `58205002` дал чек за 608 мс. В `addb2302` подтверждены 3/3 без лишнего разрыва после 10 с. В `76606d4d` подтверждены 4/4 на той же паре, восстановление за 474 и 497 мс, счётчик обрывов у обоих вырос с 1 до 2. В `73adddb1` все пять сообщений приняты по одному разу, четыре чека. При потере чека зафиксирован PathStalled через 11,785 с с `relay_unhealthy=true`, следующий чек получен через 17,474 с после отключения. Все восемь клиентов завершились штатно.
- Пройдены форматирование, Clippy с запретом предупреждений и 262 теста (261 модульный и один интеграционный). Условия проверки ограничены одним Mac и управляемым стендом. Физически разные сети и постоянная доступность внешнего релея не проверены. Tailscale, Exit Node и системные разрешения не менялись.

## 20. Этап 04 — account-based-contacts

Этап 03 завершён в `34fe9a6`, требования перенесены в [profile-storage](openspec/specs/profile-storage/spec.md). На этапе 04 проверены переход SQLite v1 → v2, сохранение локального контакта при явной привязке аккаунта и отзыв всех его разрешений. Клиент со схемой v1 больше не откроет базу v2. Привязка событий в очереди к конкретному разрешению и общий чат относятся к этапу 05. Подтверждение в TUI относится к этапу 08.

После повторного ревью пройдены fmt, Clippy, 364 теста, проверка сборки на Rust 1.91.0 и строгая проверка OpenSpec. В двух подписанных клиентах с отключёнными релеями проверены обмен и перезапуск Bob. Все четыре сообщения появились у адресатов, отправители получили квитанции.

## 21. Этап 05 — account-based-chat

В тестах `application::chat_session::tests::routing` три изолированных профиля разработки связаны через локальный Iroh без релеев. Alice проверила подписанный список из основного и привязанного устройств Bob. Первый отказ основного устройства не вызвал пересылки. После его переподключения следующая ручная отправка дошла до второго устройства. После отключения второго и одобрения Alice на основном следующие две отправки дошли до основного, в том числе после возвращения второго. Каждое из трёх принятых сообщений появилось один раз.

В отдельном запуске без одобрения на обоих устройствах перед каждой из четырёх отправок проверялись оба подключения. Порядок отказов — основное, второе, основное, второе. Счётчики на принимающей стороне зарегистрировали по два отказа и ни одного принятого сообщения.

## 22. Этап 06 — multi-relay-nostr-discovery

В сборке этапа 04 по одному разу запрашивали публичный пример из NIP-19 командой discover lookup. До конца ответа без ростера дошли relay.primal.net (0,443 с), relay.snort.social (1,527 с) и relay.nostr.net (0,457 с). У relay.damus.io получен HTTP 503 (0,770 с), у nos.lol неожиданный ответ, у relay.nostr.band истёк срок ожидания. Публичных записей в этой проверке не было.

Для начального поиска выбраны корневые WSS-адреса первых трёх релеев. Только для Primal на двух Mac ранее проверены подтверждение записи и получение ростера (см. §6 продуктового плана), поэтому только его предлагаем для публикации. Отправка требует отдельного согласия. Разовые результаты не гарантируют доступности.

На уровне приложения реализованы параллельный поиск, проверка подписанных ответов с учётом неполных результатов, повторная проверка NIP-05, предпросмотр nprofile и учёт подтверждений публикации по каждому релею. Согласие на повторы относится к конкретному списку устройств и выбранным адресам. Экраны профиля, поиска и настроек остаются в этапах 07–09. CLI использует только указанный `--relay` и не планирует повторов.

На одном Mac в изолированных профилях проверен переход со сборки этапа 05 на `config.toml` v2 и SQLite v3. Предыдущие версии клиента не читают обновлённые файлы. Аккаунт и оба номера разрешений сохранились, целей публикации после перехода не было. Локальный WebSocket-релей обработал три EVENT и четыре REQ. Во время отдельного неудачного поиска через CLI два подписанных клиента в режиме Direct only продолжали обмен сообщениями. За весь прогон с перезапуском Bob подтверждены 4 из 4 сообщений без видимых дублей. Публикаций на внешних релеях в этом прогоне не было.

## 23. Этап 07 — tui-account-profile

В подписанных клиентах с изолированными профилями разработки проверили первый запуск без публикации, сохранение локального имени, перезапуск, выбор передачи только npub и ограничения привязанного устройства. После перехода базы этапа 06 с SQLite v3 на v4 идентификаторы аккаунта и обоих разрешений сохранились. Имя отсутствовало, целей публикации не было, проверка целостности прошла. Переход односторонний, старые клиенты v4 не читают.

На экране 40×12 подтверждение клавишей y было недоступно до прокрутки предупреждения. Отмена не вызвала трафика. После согласия локальный релей получил один EVENT без имени, перезапуск не вызвал повторной отправки. Проверили обновление и остановку публикации. Во всех десяти прогонах с двумя релеями подтверждение от одного и отказ второго дали Partial. После обрыва, остановки публикации и перезапуска повторов не было.

При удержании identity.lock выход раньше занимал до 4,71 с, а после y и Esc мог уйти EVENT. После исправления в четырёх проверках Esc и Ctrl+C во время подготовки и подтверждения отработали за 21–52 мс без отправки. После перезапуска публикация оставалась отключённой. При зависшем релее чат работал в обе стороны. Публичных записей не делали. Для проверки DNS и содержимого копии использовали тестовые реализации, системный буфер обмена не меняли.

После независимого ревью и исправлений прошли форматирование, Clippy, 430 тестов, проверка сборки на Rust 1.91.0 и строгая проверка OpenSpec.

## 24. Этап 08 — tui-friend-discovery

На одном Mac запустили подписанные клиенты в изолированных профилях разработки, с локальным Nostr-релеем и прямым транспортом Iroh. Alice и Bob добавили друг друга через TUI. Проверили отмену на обоих экранах, отказ при добавлении себя, повторное добавление и локальный псевдоним. Релей получил 2 EVENT и 5 REQ. Все четыре сообщения дошли, в том числе после перезапуска при недоступном поиске. Публичных записей не делали.

Контакт, созданный сборкой этапа 07 по идентификатору устройства, привязали к аккаунту без перезапуска. Сохранились идентификатор контакта, ключ, переписка и черновик. После ручной отправки черновик дошёл один раз. При приостановке клиента Bob отправка завершилась со статусом Unconfirmed без повтора. В отдельном прогоне во время фонового поиска оставили выбранной Carol. Входящее сообщение Bob сохранило счётчик 1 после привязки вместе с псевдонимом и идентификатором контакта. Счётчик обнулился при выборе Bob.

После удаления старая запись не восстановила доступ. Новая потребовала предупреждения и явного Restore. После перезапуска идентификатор контакта сохранился. На тестовых сервисах проверили смену владельца адреса без запроса нового ключа на релеях.

После независимого ревью и исправлений прошли форматирование, Clippy, 447 тестов, проверка сборки на Rust 1.91.0 и строгая проверка OpenSpec.

## 25. Этап 09 — tui-application-settings

На одном Mac в двух подписанных клиентах с изолированными профилями разработки проверили настройки Iroh и Nostr. После каждого сохранения сверяли `config.toml` v2. У нового релея обе опции были выключены. Проверили отмену, пустой список поиска и предпросмотр с одним вторым релеем. Редактор Iroh отклонил URL с параметрами запроса. Допустимый путь сохранился, его контрольная строка не появилась в терминале, JSONL или трассировке.

После обрыва при включённых повторах отключили Publish и проверили предупреждение. Повторное включение не вызвало отправки за время наблюдения более восьми секунд и после двух перезапусков с переопределением режима и без него. Отключение релея Iroh и удаление релея Nostr сохранились. Первый локальный релей получил 3 EVENT, два подтвердил, а в одном случае намеренно оборвал соединение. На 2 REQ он отправил 2 EOSE. Второй релей не получил запросов или публикаций. Публичных записей не делали. Все 10 сообщений прошли по прямому IP-соединению с квитанциями.

В тестах сессии проверили отказ при создании нового транспорта, откат и запоздалое подтверждение публикации. После независимого ревью и исправлений прошли форматирование, Clippy, 462 теста, проверка сборки на Rust 1.91.0 и строгая проверка OpenSpec.

## 26. Этап 10 — hide-transport-identities

В TUI убрали ручное добавление и копирование Iroh ID. Существующие контакты сохранили доступ. В шести сеансах на одном Mac проверили 2012 снимков терминала размером 176×50, 40×12 и 24×7. Интерфейс не показывал полные, перенесённые или сокращённые идентификаторы устройств. Исправили раскрытие пути при запуске, когда HOME содержал ID, и проверили сообщения об ошибках загрузки профиля и настроек.

В подписанных клиентах с изолированными профилями разработки Alice и Bob выбрали имена, разрешили публикацию на локальном релее и добавили друг друга через TUI. После перезапуска и обрыва поиска оба сообщения дошли напрямую. Привязка контакта этапа 07 сохранила псевдоним, идентификатор контакта, переписку и черновик.

В прогоне с третьим профилем на пять уникальных отправок получили четыре квитанции. При приостановке Bob сообщение осталось Unconfirmed без повтора на другом устройстве. Отдельная ручная отправка на привязанное устройство дошла. После принятия отзыва и перезапуска остался один контакт с одним разрешённым устройством.

После независимого ревью и исправлений прошли форматирование, Clippy, 460 тестов, проверка сборки на Rust 1.91.0, проверка подписи и строгая проверка OpenSpec. Использовали тестовые DNS и буфер обмена. Публичных записей не делали. Второго физического Mac не было, проверка между двумя машинами остаётся открытой.
