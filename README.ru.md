<div align="center">

# Release Kit

Проверьте Git-репозиторий, подготовьте файлы выпуска, опубликуйте их в локальный каталог или на GitHub и проверьте результат.

[English](README.md) · **Русский** · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[Установка](#установка) · [Первая проверка](#первая-проверка-в-существующем-проекте) · [Подготовка выпуска](#подготовка-выпуска) · [Документация](#документация)

</div>

## Установка

Исполняемому файлу нужен Git в `PATH`. Сборки для Linux требуют glibc 2.35 или новее (x64 или arm64). macOS поддерживается на Intel и Apple silicon. В Windows используется сборка x64, на arm64 она работает через эмуляцию. Сборки Linux не поддерживают Alpine и другие дистрибутивы на musl.

<details>
<summary><strong>Linux, macOS или Git Bash в Windows</strong></summary>

Для Git Bash нужен `unzip`.

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

</details>

<details>
<summary><strong>Windows PowerShell или командная строка Windows</strong></summary>

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

</details>

<details>
<summary><strong>Готовые архивы</strong></summary>

| Система | Архив |
| --- | --- |
| Linux x64 | [`relkit-x86_64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-unknown-linux-gnu.tar.gz) |
| Linux arm64 | [`relkit-aarch64-unknown-linux-gnu.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-unknown-linux-gnu.tar.gz) |
| macOS Intel | [`relkit-x86_64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-apple-darwin.tar.gz) |
| macOS Apple silicon | [`relkit-aarch64-apple-darwin.tar.gz`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-aarch64-apple-darwin.tar.gz) |
| Windows x64 / Arm | [`relkit-x86_64-pc-windows-msvc.zip`](https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-x86_64-pc-windows-msvc.zip) |

Скачайте архив для своей системы. Перед распаковкой [проверьте контрольную сумму и аттестации](docs/distribution.md#integrity-and-trust). Поместите `relkit` из верхнего каталога tar-архива или `relkit.exe` из корня ZIP в каталог из `PATH`.

Установщик sh проверяет архив только при наличии `sha256sum`. Установщик PowerShell полагается на HTTPS и неизменяемость выпуска.

</details>

Откройте новый терминал и выполните `relkit --version`.

В репозитории с закреплённой версией установленная команда по умолчанию запускает закреплённую сборку. Перед запуском в репозитории, которому вы не доверяете, задайте `RELKIT_DELEGATE=0`.

## Первая проверка в существующем проекте

В корне Git-репозитория создайте `relkit.toml` или добавьте эту настройку в существующий файл.

```toml
[exposure]
required_ignores = [".cache"]
```

Добавьте `.cache/` в `.gitignore` и создайте каталог `.cache`, если его ещё нет. Затем выполните команду.

```text
relkit audit
```

Перед выпуском вы перенесли инструкцию по развёртыванию. Вот что покажет аудит, если README всё ещё ссылается на прежний путь.

```text
$ relkit audit
[README.md]:
[ERROR] .../docs/deploy.md (at 3:9) | File not found. Check if file exists and path is correct
```

Исправьте ссылку и повторите `relkit audit`. Код `0` означает, что настроенные проверки пройдены.

При первой проверке relkit может скачать Betterleaks и Lychee и проверить их целостность. Аудит охватывает отслеживаемые файлы и неотслеживаемые файлы, которые Git не игнорирует.

<details>
<summary><strong>Коды выхода и область проверки</strong></summary>

Код `1` означает, что найдены проблемы, например битая ссылка. Код `2` означает ошибку настройки или выполнения. Если [закреплённая сборка не запускается](docs/ru/updates.md#закрепление-и-его-обёртки), появятся сообщение `relkit wrapper:` и код `3`. Этот же код возвращает [шаг выпуска, который ещё не завершён](docs/cli-json.md#summary-line-and-stage-lines).

Проверьте содержимое будущего коммита командой `relkit audit --staged`. Сначала добавьте `relkit.toml` и настройки сканера в индекс. Перед открытием репозитория запустите `relkit audit --history`, чтобы проверить доступную локально историю, включая старые коммиты. Для этого нужен полный клон без изменений в отслеживаемых файлах.

</details>

<details>
<summary>Настройки сканера</summary>

Без файла конфигурации Betterleaks применяет свои правила по умолчанию. Настройки можно задать по [примеру .betterleaks.toml](examples/audit/.betterleaks.toml).

```toml
title = "project secret scanning"
betterleaksMinVersion = "1.8.1"

[extend]
useDefault = true
```

</details>

## Подготовка выпуска

Укажите команды сборки и проверок и список файлов в `[release]` в `relkit.toml`. Запустите `relkit release prepare <version>`, подставив версию выпуска. Команда выполнит проверки и зафиксирует подготовленные файлы и их контрольные суммы. Затем [проверьте план, опубликуйте файлы и проверьте результат](docs/local-releases.md#commands). По умолчанию файлы попадают в локальный каталог. Можно выбрать [публикацию на GitHub](docs/local-releases.md#optional-github-delivery).

## Документация

[Политика и области аудита](docs/ru/audit.md) · [Закрепление версии, хуки и переход с Python](docs/ru/updates.md) · [Указатель документации](docs/ru/README.md)

На английском: [JSON и коды выхода](docs/cli-json.md) · [Заметки к выпуску](docs/notes.md) · [Локальные выпуски и публикация на GitHub](docs/local-releases.md) · [Адаптер GitHub Actions](docs/release-coordinator.md)

[Участие в разработке](CONTRIBUTING.md) · [Сообщить об уязвимости](SECURITY.md)

[Лицензия MIT](LICENSE) · [Лицензии сторонних компонентов](THIRD-PARTY-LICENSES.md)
