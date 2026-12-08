# MoreCore

Многопоточное высокопроизводительное ядро сервера **Minecraft: Java Edition** на **Rust**.

- Клиенты **1.16.5, 1.21.4 и 1.21.11** одновременно, в одном мире.
- **Многопоточный тик по регионам** + параллельные чанки, свет, сеть, сохранение.
- Минимальное потребление RAM и CPU, без GC-пауз.
- **Velocity modern forwarding**, BungeeCord/BungeeGuard, PROXY protocol.
- **Java-плагины Paper/Bukkit** через встроенный мост; нативные Rust-плагины.
- Ванильное поведение по умолчанию — оптимизации не урезают механики.

> Статус: ранняя разработка (этап M0). Текущее состояние — [docs/STATUS.md](docs/STATUS.md).

## Документы

| Документ | Назначение |
|---|---|
| [docs/TZ.md](docs/TZ.md) | Техническое задание: что и как делаем |
| [docs/STATUS.md](docs/STATUS.md) | Что сделано / в работе / дальше |
| [docs/USER_REQUESTS.md](docs/USER_REQUESTS.md) | Требования владельца дословно |
| [docs/DECISIONS.md](docs/DECISIONS.md) | Архитектурные решения |
| [AGENTS.md](AGENTS.md) | Правила для разработчиков и ИИ-агентов |

## Сборка

Нужен Rust stable (1.85+).

```bash
cargo build --release -p morecore
```

Бинарник: `target/release/morecore`.

MoreCore не связан с Mojang Studios или Microsoft. Minecraft — товарный знак Mojang Synergies AB.
