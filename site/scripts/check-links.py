#!/usr/bin/env python3
"""Fails when a page in the built site (dist/) links to a page or file of the site that does not exist.

Usage: python3 scripts/check-links.py dist
"""
import os, re, sys, urllib.parse
root = sys.argv[1]; base = '/edgewit'
bad = []
for d, _, files in os.walk(root):
    for f in files:
        if not f.endswith('.html'): continue
        p = os.path.join(d, f)
        url = '/' + os.path.relpath(p, root).replace('index.html', '')
        html = open(p).read()
        for href in re.findall(r'href="([^"#?]*)(?:[#?][^"]*)?"', html):
            if not href or href.startswith(('http', 'mailto:', 'data:')): continue
            target = urllib.parse.urljoin(base + url, href)
            if not target.startswith(base): bad.append((url, href, 'outside base')); continue
            rel = target[len(base):].lstrip('/')
            cand = os.path.join(root, rel)
            if not (os.path.isfile(cand) or os.path.isfile(os.path.join(cand, 'index.html'))):
                bad.append((url, href))
for b in sorted(set(bad)): print(b)
print(f'internal links checked, {len(set(bad))} broken')
sys.exit(1 if bad else 0)
