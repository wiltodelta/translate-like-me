# /// script
# requires-python = ">=3.12"
# dependencies = ["playwright"]
# ///
"""Render the Mac App Store screenshots: uv run docs/app-store/kit/render.py"""

from pathlib import Path

from playwright.sync_api import sync_playwright

KIT = Path(__file__).resolve().parent
OUT = KIT.parent / "screenshots"

with sync_playwright() as playwright:
    browser = playwright.chromium.launch()
    page = browser.new_page(
        viewport={"width": 1440, "height": 900}, device_scale_factor=2
    )
    page.goto((KIT / "design.html").as_uri())
    for index in range(page.evaluate("scenes.length")):
        box = page.evaluate("i => draw(i)", index)
        if box["content"] > box["foot"] - 10:
            raise SystemExit(f"Layout overflow: {box}")
        page.screenshot(path=OUT / f"{box['name']}.png")
    browser.close()
