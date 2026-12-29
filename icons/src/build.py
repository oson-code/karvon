#!/usr/bin/env python3
"""Generates the logo and tray SVGs from one camel shape, so every state stays in step.

Usage: build.py <output directory>
"""
import sys
from pathlib import Path

# Two-humped camel on a 32 x 32 grid. The path faces right; FLIP turns it left, so that badges
# in the bottom right corner cover its back and never cut through the neck.
FLIP = "matrix(-1 0 0 1 32 0)"
CAMEL = (
    "M3.6 27.4 C3.2 19.4 4.8 11.6 8.6 11.6 C11.4 11.6 11.9 15.8 13.6 15.8 "
    "C15.3 15.8 15.5 11.6 18.3 11.6 C21.2 11.6 21.1 17.6 22.9 17.6 "
    "C24.5 17.6 23.9 12.4 24 9.4 C24.1 6.6 25.4 5.2 27.4 5.2 "
    "C29.2 5.2 30.6 6.4 30.6 7.8 C30.6 9.2 29.6 9.7 28.3 9.7 "
    "C27.5 9.7 27.4 10.3 27.4 11.4 C27.4 17.4 26.6 21.2 23 22.6 "
    "L23 27.4 L19.6 27.4 L19.2 23.2 L8.2 23.2 L7.2 27.4 Z"
)
SHIELD = "M24.5 16.6 L31 18.8 V23.6 C31 27.4 28.4 30 24.5 31.4 C20.6 30 18 27.4 18 23.6 V18.8 Z"
TRIANGLE = "M24.5 17 L31.6 30.6 H17.4 Z"
INK = "#000000"  # replaced per theme by scripts/render-icons.sh


def svg(body: str) -> str:
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32" '
        f'width="32" height="32">{body}</svg>\n'
    )


def badge(shape: str, mark: str) -> str:
    """The camel with a badge in the corner and a clear gap around it."""
    return svg(
        '<mask id="gap"><rect width="32" height="32" fill="#fff"/>'
        f'<path d="{shape}" fill="#000" stroke="#000" stroke-width="3" stroke-linejoin="round"/></mask>'
        f'<g mask="url(#gap)"><path d="{CAMEL}" fill="{INK}" transform="{FLIP}"/></g>'
        f'<mask id="mark"><rect width="32" height="32" fill="#fff"/>{mark}</mask>'
        f'<path d="{shape}" fill="{INK}" mask="url(#mark)"/>'
    )


def outline() -> str:
    return svg(
        f'<path d="{CAMEL}" fill="none" stroke="{INK}" stroke-width="2.2" stroke-linejoin="round" transform="{FLIP}"/>'
    )


def solid() -> str:
    return svg(f'<path d="{CAMEL}" fill="{INK}" transform="{FLIP}"/>')


def logo() -> str:
    """App icon: the camel walking a route between two points, on a rounded tile."""
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">'
        '<defs><linearGradient id="sky" x1="0" y1="0" x2="0" y2="1">'
        '<stop offset="0" stop-color="#14777A"/><stop offset="1" stop-color="#0A3F41"/>'
        "</linearGradient></defs>"
        '<rect x="64" y="64" width="896" height="896" rx="208" fill="url(#sky)"/>'
        '<g transform="translate(187 148) scale(20.6)">'
        f'<path d="{CAMEL}" fill="#F6E7C8" transform="{FLIP}"/></g>'
        '<path d="M250 806 H774" stroke="#F2A541" stroke-width="30" stroke-linecap="round"/>'
        '<circle cx="250" cy="806" r="40" fill="#F2A541"/><circle cx="774" cy="806" r="40" fill="#F2A541"/>'
        "</svg>\n"
    )


def main() -> None:
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    tick = '<path d="M21.4 23.8 L23.7 26.2 L27.8 21.6" fill="none" stroke="#000" stroke-width="2"/>'
    bang = (
        '<path d="M24.5 21.4 V25.6" stroke="#000" stroke-width="2.2"/>'
        '<circle cx="24.5" cy="28.1" r="1.25" fill="#000"/>'
    )
    files = {
        "logo.svg": logo(),
        "tray-off.svg": outline(),
        "tray-proxy.svg": solid(),
        "tray-tun.svg": badge(SHIELD, tick),
        "tray-problem.svg": badge(TRIANGLE, bang),
        # Marks inside the badges are unreadable below 20 px, so small icons go without.
        "tray-tun-small.svg": badge(SHIELD, ""),
        "tray-problem-small.svg": badge(TRIANGLE, ""),
    }
    for name, content in files.items():
        (out / name).write_text(content)


if __name__ == "__main__":
    main()
