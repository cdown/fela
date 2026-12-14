# fela

fela is a small, keyboard-driven image viewer for Linux and Windows. It is
heavily inspired by [(n)sxiv](https://nsxiv.codeberg.page/).

Compared to (n)sxiv, it is made for going through large JPEGs and camera RAWs
quickly, including on slow disks and network paths.

## Usage

    % fela ~/photos
    % fela --max-depth 1 ~/photos
    % fela -f DSC01234.ARW
    % find . -name '*.jpg' | fela -i -o

Directory arguments are searched recursively. `--max-depth 1` limits the search
to images directly inside each directory. `--max-depth 0` opens only the files
given as input.

## Keys

| Key                     | Action                                               |
|-------------------------|------------------------------------------------------|
| `n`, `x`, Space         | Next image                                           |
| `p`, `z`, Backspace     | Previous image                                       |
| `]`, `[`                | Forward and back by `jump` images                    |
| `g`, `G`                | First image, last image or image number *count*      |
| `+`, `-`                | Zoom in and out                                      |
| `=`                     | One image pixel per screen pixel, or *count* percent |
| `w`, `W`                | Fit large images to the window, fit all images       |
| `h` `j` `k` `l`, arrows | Pan when zoomed in                                   |
| `s`                     | Toggle sharpness checking                            |
| `<`, `>`                | Rotate                                               |
| `m`, `M`                | Mark, unmark                                         |
| `N`, `P`                | Next and previous marked image                       |
| Ctrl-m                  | Invert all marks                                     |
| `c`, `C`                | Copy current or marked canonical paths               |
| Alt-c, Alt-C            | Copy current or marked filenames                     |
| Ctrl-u                  | Remove all marks                                     |
| `i`                     | Import marks from a file                             |
| `dd`, `DD`              | Delete current or marked files                       |
| `y`, `Y`                | Move current or marked files to a folder             |
| `r`                     | Reload                                               |
| `b`                     | Toggle the status bar                                |
| `f`                     | Toggle fullscreen                                    |
| Ctrl-x                  | Send the next key to the key handler                 |
| `q`                     | Quit if no files are marked                          |
| `Q`                     | Quit even with marked files                         |

Most keys take a vim-style count typed before them. For example, `5n` goes five
images forward.

The first `d` or `D` shows what will be deleted. Press the same key again to
delete permanently. Escape, another shortcut, or loss of focus cancels the
prompt.

The folder picker opens in the current file's folder for `y` and in the
nearest common parent of the marked files for `Y`. On Linux it uses the
desktop portal or Zenity. Files with names already present in the destination
stay where they are.

`i` imports one path per line, in the same format as `fela -o`. Relative paths
are resolved from fela's working directory. Matching images are added to the
existing marks. The status bar shows how many images were marked and how many
paths were ignored because they were outside the image list. Use Tab and
Shift+Tab to review ignored paths.

## Configuration

fela reads `%APPDATA%\fela\config.toml` on Windows, and
`$XDG_CONFIG_HOME/fela/config.toml` on Linux. These are the defaults:

    jump = 5
    navigation_repeat_ms = 50
    prefetch_bias = 3
    prefetch_jump = true
    prefetch_inflight = 4
    cache_mb = 512
    fullscreen = false

## Key handling

fela supports key handlers. To use them, press Ctrl-x and then another key.
fela then runs the handler with the key sent as its last argument and sends
marked paths on stdin, one per line.

You can write key handlers in any language. For example, on Linux with a script
or program:

    handler = ["/home/cdown/.config/nsxiv/exec/key-handler"]

Or on Windows, with a handler written in PowerShell:

    handler = ["powershell", "-NoProfile", "-File", "C:\\Users\\cdown\\key-handler.ps1"]

    param($key)
    $files = @($input)
    switch ($key) {
        'C-d' { Remove-Item -LiteralPath $files }
    }
