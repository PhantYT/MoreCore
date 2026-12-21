# tools/datagen — данные версий Minecraft

Скрипт `datagen.py` скачивает открытые наборы данных (их авторы получают их официальным генератором
данных Mojang), проверяет их и пишет нормализованный JSON в `data/<версия>/`. Крейт `morecore-data`
превращает эти файлы в таблицы Rust во время сборки (`build.rs`), поэтому для сборки MoreCore сеть,
Java и Python не нужны.

## Запуск

```bash
python3 tools/datagen/datagen.py                 # скачать (в target/datagen-cache) и сгенерировать data/
python3 tools/datagen/datagen.py --offline       # только из кеша
```

## Что получается (`data/<версия>/`)

| Файл | Содержимое | Источник |
|---|---|---|
| `version.json` | имя, протокол, DataVersion | константы скрипта |
| `blocks.json` | блоки в порядке реестра: первое и дефолтное состояние, свойства (по имени, значения в порядке ванилы), твёрдость, свет | minecraft-data + проверка mcmeta |
| `items.json`, `entities.json` | предметы и сущности в порядке реестра | minecraft-data |
| `registries.json` | пары `[id, имя]` для реестров с известными ID: block, item, entity_type, fluid, sound_event, mob_effect, particle_type, data_component_type, entity_data_serializer (+ biome/enchantment у 1.16.5) | minecraft-data |
| `packets.json` | имена пакетов по состояниям и направлениям, индекс = ID пакета | minecraft-data |
| `synced_registries.json` | 1.21.x: реестры фазы configuration (порядок реестров, записи по алфавиту — как отправляет ванила, NBT записей); 1.16.5: dimension codec и dimension из Join Game | minecraft-data (снимок логина), mcmeta (списки записей, JSON датапака) |
| `tags.json` | теги (вложенные теги раскрыты) для реестров, которые MoreCore отправляет клиенту | mcmeta |
| `reference/protocol.json` | полные раскладки полей пакетов (справочник для разработчиков, сборкой не используется) | minecraft-data |

## Проверки

- диапазоны состояний блоков непрерывны, свойства отсортированы по имени, дефолтное состояние совпадает
  с независимым набором mcmeta (значит, порядок значений свойств верный);
- ID предметов, сущностей, пакетов плотные;
- теги раскрываются без циклов.

## Перепроверка официальным генератором (у владельца, локально)

В среде ИИ-агента запуск `server.jar` заблокирован политикой, поэтому используется открытая выгрузка.
Владелец может перепроверить данные официальным генератором:

```bash
# 1.21.x (bundler jar)
java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports --output reports-out/1.21.11
# 1.16.5
java -cp server.jar net.minecraft.data.Main --reports --output reports-out/1.16.5
python3 tools/datagen/datagen.py --official-reports reports-out
```

Тогда `datagen.py` сверит состояния блоков с официальным отчётом `blocks.json`.

## Известные пробелы

Порядок ID встроенных реестров, которых нет в открытых данных (game_event, point_of_interest_type,
block_entity_type, menu, command_argument_type для 1.16.5 и др.), пока не выгружается. Когда понадобятся —
взять из официального `registries.json` (см. выше) и добавить в скрипт.

## Проверка снимка Незера для Java-эталона

Для тестового TSV вида `morecore-nether-prefix-v1` (1.21.11, seed 0, центр чанков
0/-16) из корня репозитория:

```bash
python3 -I tools/datagen/verify-nether-prefix.py /path/to/prefix.tsv
python3 -I tools/datagen/verify-nether-prefix.py --self-test
```

Проверяются порядок и координаты записей, полные состояния блоков и имена биомов
по локальному каталогу 1.21.11. Команда не запускает Java, не меняет мир и не
подтверждает совпадение генерации с ванилью.

`WorldgenNetherPrefixHydrationProbe.java` — следующий, пока только
компилируемый этап: подготовлен код заполнения отдельных `ProtoChunk`
из этого снимка и обратной проверки блоков и биомов. Проверена компиляция
JDK 21 с отключёнными процессорами аннотаций по локальному именованному
API 1.21.11. Пробу не запускали; корректность чтения через Java и совпадение
с ванильной генерацией не подтверждены. Код не содержит размещения руд.

Для просмотра конкретных расхождений в одном чанке остановленной копии
мира, например на высотах Y=112..127:

```bash
morecore world-compare-nether-center 64 0 /path/to/stopped-copy --section 7
```

Доступны секции 0–7 по 16 блоков высоты. Вывод показывает общий счётчик
для выбранной секции и до 16 координат в порядке Y, Z, X. Без
`--section` обычный отчёт не меняется. Мир не записывается; сравнение с
выбранными этапами не подтверждает совпадение с ванильной генерацией.
