# J0: описатели и зависимости Java-плагинов

Поддержки загрузки Java-плагинов ещё нет. Здесь описана автономная
проверка метаданных, не запуск сервера с плагинами.

## Проверить отдельный архив

Инспектор читает только корневой `plugin.yml` в указанном обычном JAR,
ничего не распаковывает на диск и не открывает классы. Нужен JDK 17+ и
уже доверенная локальная копия SnakeYAML 2.6. Не указывайте сам
проверяемый JAR в classpath.

```sh
java -cp /trusted/snakeyaml-2.6.jar \
  tools/plugin-preflight/PluginDescriptorInspect.java /path/to/fixture.jar
```

Выводятся `name`, `main`, `version`, `api-version` и списки `depend`,
`softdepend`, `loadbefore`. После основных полей могут идти `provides`, `load` и `libraries` в этом порядке. Успешная проверка не означает, что плагин
загрузится. Инспектор намеренно отклоняет неподдерживаемые поля,
`paper-plugin.yml`, дубли, якоря и противоречивые типы YAML. Проверяйте
копию в стабильном локальном каталоге: это не наблюдатель за директориями
и не защита от параллельной подмены файлов.

Проверки на искусственных архивах:

```sh
python3 tools/plugin-preflight/test-inspector.py /trusted/snakeyaml-2.6.jar
```

## Порядок зависимостей

Внутренний Rust API принимает уже разобранные данные. Он учитывает
обязательные и доступные необязательные зависимости, а также
`loadbefore`. Для независимых имён порядок алфавитный. При отсутствии
обязательной зависимости, конфликте имён или цикле проверка возвращает
ошибку, не частичный порядок. Можно передать текстовые экспорты инспектора в автономную команду:

```sh
java -cp /trusted/snakeyaml-2.6.jar \
  tools/plugin-preflight/PluginDescriptorInspect.java /path/to/fixture.jar > fixture.txt
morecore plugin-plan fixture.txt other-fixture.txt
```

Команда принимает только явно переданные обычные файлы. Каждый экспорт
должен содержать семь полей из вывода инспектора и необязательные последние поля `provides`, `load` и `libraries` в указанном порядке
и заканчиваться переводом строки. Принимаются LF и CRLF, только ASCII; в
старой версии Windows PowerShell для экспорта используйте
`| Set-Content -Encoding ascii fixture.txt`. Если один файл неверен,
частичного плана нет. Сервер, JVM и классы по данным экспорта не запускаются.

[Описание полей plugin.yml](https://docs.papermc.io/paper/dev/plugin-yml/) ·
[Отдельный формат Paper-плагинов](https://docs.papermc.io/paper/dev/getting-started/paper-plugins/)

Уникальные псевдонимы из `provides` разрешаются с учётом регистра для
`depend` и `softdepend`; сам плагин в результате перечисляется один раз.
Совпадение псевдонима с настоящим именем или другим псевдонимом (даже при
разнице регистра) отклоняет весь план. `loadbefore` с псевдонимом пока
отклоняется явно, поскольку автономный план не копирует порядок загрузки Paper.
[Описание provides для Paper 1.21.11](https://jd.papermc.io/paper/1.21.11/org/bukkit/plugin/PluginDescriptionFile.html#getProvides())

План выделяет стадии `STARTUP` и `POSTWORLD` (вторая используется по
умолчанию). Действующее ребро зависимости или порядка, которое требовало
бы выполнить `POSTWORLD` перед `STARTUP`, отклоняется. Это консервативная
проверка метаданных, не запуск жизненного цикла Bukkit.
[Фазы в Paper 1.21.11](https://jd.papermc.io/paper/1.21.11/org/bukkit/plugin/PluginDescriptionFile.html#getLoad())


Неуказанный `api-version` отмечается как `LEGACY` в экспорте и отдельной
строкой плана. Это не заключение о совместимости с конкретной версией.
Информационные поля `description`, `prefix`, `author`, `authors`,
`contributors` и `website` проходят проверку типа и предела размера,
но не влияют на порядок и не открывают ссылки.
[Описание метаданных Paper](https://docs.papermc.io/paper/dev/plugin-yml/)

Указанные в `libraries` зависимости выводятся отдельно как нерешённые:
разрешены три компонента `group:artifact:version` с фиксированной версией;
диапазоны, snapshots, пути, URL, типы и классификаторы не принимаются.
Коллизии имени группы и артефакта внутри одного описателя отклоняются.
Эти строки не меняют порядок плагинов, не запускают загрузку из Maven
и не изменяют classpath.
[Механизм libraries в Paper](https://docs.papermc.io/paper/dev/plugin-yml/#libraries)

## Отдельный отчёт Paper

Для `paper-plugin.yml` нужна явная опция `--paper` перед архивом.
Отчёт указывает, присутствует ли также `plugin.yml`, но не разбирает его
в этом режиме. Описатели `bootstrap` и `server` не смешиваются; для
каждой зависимости выводятся отдельно порядок, обязательность и доступ
к classpath. Неуказанный порядок сохраняется как `UNSPECIFIED`.
`bootstrapper` и `loader` показываются только как имена классов.
Формат начинается с `format=paper-report`, поэтому старая команда
`plugin-plan` его отклоняет: порядок запуска Paper-плагинов не вычисляется.
[Описание двух фаз Paper](https://docs.papermc.io/paper/dev/getting-started/paper-plugins/#dependency-declaration)

Внутренний Rust API для Paper принимает уже разобранные данные и
строит два независимых плана. В bootstrap входят только плагины с
объявленным bootstrapper, в server все переданные Paper-плагины.
Обязательная зависимость проверяется даже без порядка; необязательная
отсутствующая выводится отдельно. Флаги classpath не применяются.
Отчёты чистых Paper-описателей можно передать в `morecore paper-plan`:
```sh
java -cp /trusted/snakeyaml-2.6.jar tools/plugin-preflight/PluginDescriptorInspect.java --paper plugin.jar > paper.txt
morecore paper-plan paper.txt other-paper.txt
```
Отчёт, в котором одновременно присутствует старый описатель, для этой
команды не подходит. Порядок печатается только после проверки всех
файлов и обеих стадий; настройки classpath лишь показываются.
