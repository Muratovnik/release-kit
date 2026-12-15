<div align="center">

# Release Kit

Проверьте Git-репозиторий, подготовьте файлы выпуска, опубликуйте их в локальный каталог или на GitHub и проверьте результат.

[English](README.md) · **Русский** · [简体中文](README.zh-CN.md)

[![Release](https://img.shields.io/github/v/release/Muratovnik/release-kit?style=flat-square)](https://github.com/Muratovnik/release-kit/releases)
[![License](https://img.shields.io/github/license/Muratovnik/release-kit?style=flat-square)](LICENSE)
[![Downloads](https://img.shields.io/github/downloads/Muratovnik/release-kit/total?label=downloads&style=flat-square)](https://github.com/Muratovnik/release-kit/releases)

[Установка](#установка) · [Первая проверка](#первая-проверка-в-существующем-проекте) · [Документация](#документация)

</div>

Вы перенесли инструкцию по развёртыванию, а в README осталась ссылка на `docs/deploy.md`. Запустите `relkit audit` перед созданием тега. Команда найдёт битую ссылку, проверит файлы на секреты и применит правила публикации проекта. Исправьте ссылку и повторите аудит. Код `0` означает, что настроенные проверки пройдены.

## Установка

Исполняемому файлу нужен Git в `PATH`. Сборки для Linux требуют glibc 2.35 или новее (x64 или arm64). macOS поддерживается на Intel и Apple silicon. В Windows используется сборка x64, на arm64 она работает через эмуляцию. Для Git Bash нужен `unzip`. Сборки Linux не поддерживают Alpine и другие дистрибутивы на musl.

Linux, macOS или Git Bash в Windows

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.sh | sh
```

Windows PowerShell или командная строка Windows

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/Muratovnik/release-kit/releases/latest/download/relkit-installer.ps1 | iex"
```

Откройте новый терминал и выполните `relkit --version`. Проверить скачанный файл можно по [инструкции для архивов и аттестаций](docs/distribution.md#integrity-and-trust) на английском.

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

При первой проверке relkit может скачать Betterleaks и Lychee и проверить их целостность. Аудит охватывает отслеживаемые файлы и неотслеживаемые файлы, которые Git не игнорирует. Код `1` означает, что найдены проблемы, например битая ссылка. Код `2` означает ошибку настройки или выполнения. Если [закреплённая сборка не запускается](docs/ru/updates.md#закрепление-и-его-обёртки), появятся сообщение `relkit wrapper:` и код `3`. Этот же код возвращает [шаг выпуска, который ещё не завершён](docs/cli-json.md#summary-line-and-stage-lines). Для проверки истории используйте `relkit audit --history` в полном клоне без изменений в отслеживаемых файлах. Проверяются только доступные локально ссылки Git.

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

## Документация

[Политика и области аудита](docs/ru/audit.md) · [Закрепление версии, хуки и переход с Python](docs/ru/updates.md) · [Указатель документации](docs/ru/README.md)

На английском: [JSON и коды выхода](docs/cli-json.md) · [Заметки к выпуску](docs/notes.md) · [Локальные выпуски и публикация на GitHub](docs/local-releases.md) · [Адаптер GitHub Actions](docs/release-coordinator.md)

[Участие в разработке](CONTRIBUTING.md) · [Сообщить об уязвимости](SECURITY.md)

[Лицензия MIT](LICENSE) · [Лицензии сторонних компонентов](THIRD-PARTY-LICENSES.md)
