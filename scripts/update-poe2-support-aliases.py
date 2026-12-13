#!/usr/bin/env python3
"""Build the support rename table from Solved Exile's public PoE2 display JSON
and PathOfBuildingCommunity/PathOfBuilding-PoE2's src/Data/Gems.lua exports.

Usage: update-poe2-support-aliases.py DISPLAY CURRENT_GEMS HISTORICAL_GEMS...
Redirect stdout to assets/poe2-support-aliases.json. The initial snapshots
are 1.0 d6633d6424df and the last 0.1–0.5 catalogues at e9de6776c42f,
8ea511bc69ae, 1474566353be, ce5a8af13fb8 and b2daddb68760.
"""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re


def gem_rows(path):
    blocks = re.findall(r'^\t\["([^"]+)"\] = \{\n(.*?)^\t\},', path.read_text(), re.M | re.S)
    for pob_id, block in blocks:
        fields = dict(re.findall(r'^\t\t(\w+) = "([^"]*)",', block, re.M))
        fields.update(re.findall(r'^\t\t(reqStr|reqDex|reqInt) = (\d+),', block, re.M))
        if fields.get("gameId"):
            yield pob_id, fields


def aliases(display, current, history):
    if display["game"] != "poe2":
        raise ValueError("Expected a PoE2 display catalogue")
    selectors = display["native"]["spaces"]["import/selector"]
    live = {(selectors[g["gameId"]], g["skillId"], g["label"]) for g in display["gems"]
            if g["support"] and not g.get("legacy") and not g.get("tags", {}).get("meta")}
    current_names = {g["label"].casefold() for g in display["gems"]}
    old_by_id, owners = defaultdict(list), defaultdict(set)
    for path in history:
        for pob_id, gem in gem_rows(path):
            owners[gem["name"].casefold()].add(gem["gameId"])
            if gem.get("gemType") == "Support":
                old_by_id[gem["gameId"]].append((pob_id, gem))

    result = []
    for pob_id, gem in gem_rows(current):
        game_id, effect, name = gem["gameId"], gem["grantedEffectId"], gem["name"]
        if gem.get("gemType") != "Support" or (game_id, effect, name) not in live:
            continue
        past = old_by_id[game_id]
        names = sorted({g["name"] for _, g in past if g["name"].casefold() not in current_names
                        and owners[g["name"].casefold()] == {game_id}})
        if not names:
            continue
        colors = {"red": int(gem["reqStr"]), "green": int(gem["reqDex"]), "blue": int(gem["reqInt"])}
        color = max(colors, key=colors.get)
        if list(colors.values()).count(colors[color]) != 1:
            raise ValueError(f"Ambiguous gem color for {name}")
        entry = dict(name=name, formerNames=names, gemId=game_id, skillId=effect,
                     pobIds=sorted({pob_id, *(key for key, _ in past)}), color=color)
        old_effects = sorted({g["grantedEffectId"] for _, g in past} - {effect})
        if old_effects:
            entry["formerSkillIds"] = old_effects
        result.append(entry)
    if not result:
        raise ValueError("No matching support renames across the supplied catalogues")
    return sorted(result, key=lambda gem: gem["name"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("display", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("history", nargs="+", type=Path)
    args = parser.parse_args()
    data = aliases(json.loads(args.display.read_bytes()), args.current, args.history)
    # Keep each short list of spellings or IDs together for catalogue reviews.
    print("[\n" + ",\n".join("  {\n" + ",\n".join(
        f"    {json.dumps(k)}: {json.dumps(v, ensure_ascii=False)}" for k, v in gem.items()
    ) + "\n  }" for gem in data) + "\n]")
