# ADR-0003: Стратегия RTC для Together Rooms

- Статус: **Rejected / Archived** (Product Reset: собственные Rooms с аудио/видео вне продукта; будущая замена — [ADR-0007](0007-effects-sync-events-only.md))
- Источники: [R-02](../research/R-02-rtc.md)

## Контекст

Together Rooms — опциональное расширение после MVP, вне объёма MVP: собственные минимальные видеокомнаты. Core-продукт не зависит от них и не имеет собственного сервера.

## Решение

- **Предпочтительно LiveKit** (Apache-2.0): свой UI, `publishTrack` принимает любой `MediaStreamTrack` (обработанный canvas-трек), data messages (reliable до 15 KiB, lossy ≤1300 B, topics), processors (track-processors-js). Сначала Cloud free tier (Build $0: 5,000 WebRTC min, 50 GB downstream, 100 concurrent).
- **Fallback: Jitsi** (IFrame API, Apache-2.0): слабая кастомизация; JaaS free 25 MAU.
- **mediasoup отклонён** на данном этапе: только SFU, signaling/TURN/клиент пишутся самостоятельно.
- Daily исключён: цены не подтверждены.

## Constraints

- Rooms must stay opt-in and must not affect Overlay working fully offline/without account. Обещания «без своего сервера», «без облака», «видео не покидает компьютер» и DoD-16 относятся к Overlay (MVP); Rooms — единственная часть, которой нужны token endpoint и аккаунт LiveKit.

## Стоимость и ограничения

- Нужен серверный token endpoint (JWT); секрет нельзя класть в бинарник. Это противоречит "без своего сервера" и допустимо только для Rooms как опциональной функции.
- Self-host: порты 7880, 7881/TCP, 50000-60000 UDP, 5349 TURN/TLS, 443, домен и сертификат.
- Платные уровни: Ship $50/мес.

## Пререквизиты (прототипы в WebView2)

1. Разрешение camera/mic (permission handler wry — unverified).
2. Secure context для `getUserMedia` в Tauri (unverified).
3. Обработанный canvas-трек (`captureStream` / insertable streams — unverified).
4. Round trip data message.
5. Token endpoint (минимальный).

Не начинать до стабилизации Overlay (Phase 2–5).
