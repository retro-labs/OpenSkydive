# SPDX-License-Identifier: GPL-3.0-only

APP := .build/OpenSkydive.app
SWIFT_PATHS := Package.swift Sources Tests

.PHONY: build run test test-live dsh-web mcp-config format lint app check

build:
	swift build --product OpenSkydive

run: app
	open "$(APP)"

test:
	swift test
	node --test Tests/Integration/*.test.mjs

test-live:
	node Tests/Integration/dsh-live.mjs

dsh-web:
	@node Integrations/config.mjs dsh

mcp-config:
	@node Integrations/config.mjs mcp

format:
	swift format --in-place --recursive $(SWIFT_PATHS)

lint:
	swift format lint --strict --recursive $(SWIFT_PATHS)
	plutil -lint Packaging/macOS/Info.plist
	@for file in Integrations/*.mjs Integrations/dsh/*.mjs Tests/Integration/*.mjs Tests/Integration/fixtures/*.mjs; do node --check "$$file" || exit 1; done

app:
	swift build -c release --product OpenSkydive
	mkdir -p "$(APP)/Contents/MacOS" "$(APP)/Contents/Resources"
	install -m 755 "$$(swift build -c release --show-bin-path)/OpenSkydive" "$(APP)/Contents/MacOS/OpenSkydive"
	install -m 644 Packaging/macOS/Info.plist "$(APP)/Contents/Info.plist"
	install -m 644 LICENSE "$(APP)/Contents/Resources/LICENSE"
	ditto Integrations "$(APP)/Contents/Resources/Integrations"
	codesign --force --sign - "$(APP)"
	codesign --verify --strict "$(APP)"

check: lint test app
