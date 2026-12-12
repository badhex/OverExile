"""Real SolvedExile Items and Skills guides on a private KWin/Xvfb seat."""
import base64
import json
from pathlib import Path
import time
import zlib


def local_build_script():
    xml = Path('tests/fixtures/game-panel-guides.xml').read_bytes()
    # A multi-stage build keeps spare items from earlier stages in Stash.
    spares = ''.join(f'<Item id="{n}">Rarity: RARE\nTravel Band {n}\nIron Ring\nImplicits: 0</Item>\n'
                     for n in range(4, 55)).encode()
    xml = xml.replace(b'<ItemSet ', spares + b'<ItemSet ', 1)
    code = base64.urlsafe_b64encode(zlib.compress(xml)).decode()
    row = {'id': 'b_guide_fixture', 'name': 'Guide fixture', 'code': code,
           'createdAt': 1, 'savedAt': 1, 'summary': {'className': 'Ranger', 'level': 2}}
    # The live site opens this device build through its normal Library button.
    return ("localStorage.setItem('solved_exile_poe2_builds_v1',JSON.stringify(" + json.dumps([row]) + "));"
            "localStorage.setItem('se:firstRunPromptDone','1');"
            "localStorage.setItem('se_save_local_chosen','1');"
            "localStorage.setItem('se:game','poe2');\n")


def exercise(*, evaluate, snapshot, wait_until, rect, click, move_pointer, click_game, screenshot, root,
             check_game_foreground, type_in_guide, scroll_at, press_launcher, search_with_launchers):
    width, height = 2560, 1440
    game_color = (48, 64, 80)
    toggle = 'button[data-overexile-guide-toggle]'
    anchors = {'inventory': [.659, .836], 'skills': [.341, .836]}
    active_tab = "document.querySelector('main.desk-work')?.dataset.deskTab"

    def test_id(name):
        return '[data-testid=' + json.dumps(name) + ']'

    def state(mode, tree, kind=None, *, timeout=8):
        def matching():
            body = snapshot()
            return body and body['mode'] == mode and body['tree'] is tree and body.get('game_panel') == kind
        wait_until(matching, f'Expected mode={mode}, tree={tree}, game_panel={kind}', timeout)

    def context(kind, opposite_edge=None, *, both=False, tree=False):
        edges = {'inventory': .65, 'skills': .35}
        data = {'kind': kind, 'anchor': anchors[kind], 'edge': edges[kind]} if kind else None
        if opposite_edge is not None:
            data['opposite_edge'] = opposite_edge
        if both:
            other = 'skills' if kind == 'inventory' else 'inventory'
            data.update(opposite_edge=edges[other], opposite_anchor=anchors[other], tree=tree)
        evaluate('window.__overexile.setGamePanel(' + json.dumps(data) + ')')

    def covered(rectangles, x, y):
        return any(r['x'] <= x < r['x'] + r['width'] and r['y'] <= y < r['y'] + r['height']
                   for r in rectangles)

    def passthrough(x, y, label):
        # Move off the previous control first so its hover tooltip can clear.
        move_pointer(x, y)
        def clear():
            body = snapshot()
            return (body and all(not covered(body[field], x, y) for field in ('rects', 'panel_rects'))
                    and not (body.get('guide_frame') and covered([body['guide_frame']], x, y)))
        wait_until(clear, f'{label} is covered by the guide at {(x, y)}')
        try:
            wait_until(lambda: screenshot().getpixel((x, y)) == game_color,
                       f'{label} hid the native game pixels at {(x,y)}')
        except AssertionError:
            screenshot().save(root / 'qa-guide-passthrough-failure.png')
            raise
        click_game(x, y)

    def tinted_gap(x, y, label):
        move_pointer(x, y)
        def empty():
            body = snapshot()
            return (body.get('guide_frame') and covered([body['guide_frame']], x, y)
                    and not covered(body['panel_rects'], x, y) and not covered(body['rects'], x, y))
        wait_until(empty, f'{label} did not pass input through its backdrop at {(x,y)}')
        rgba = evaluate(r"""getComputedStyle(document.querySelector('[data-overexile-guide-frame]'))
                            .backgroundColor.match(/[\d.]+/g).map(Number)""")
        assert len(rgba) == 4 and 0 < rgba[3] < 1, rgba
        expected = [round(game*(1-rgba[3]) + tint*rgba[3]) for game, tint in zip(game_color, rgba)]
        try:
            wait_until(lambda: all(abs(a-b) <= 2 for a,b in zip(screenshot().getpixel((x,y)),expected)),
                       f'{label} did not blend the guide with the game at {(x,y)}')
        except AssertionError:
            capture = screenshot()
            capture.save(root / 'qa-guide-blend-failure.png')
            print(f'GUIDES {label} at {(x,y)} expected {expected}, got {capture.getpixel((x,y))}',flush=True)
            raise
        click_game(x, y)

    def centered_frame(kind):
        previous = None
        def settled():
            nonlocal previous
            frame = snapshot().get('guide_frame')
            bounds = evaluate("""(() => {
                const frame=document.querySelector('[data-overexile-guide-frame]:not([hidden])');
                if (!frame) return null;
                const r=frame.getBoundingClientRect(); return [r.x,r.y,r.width,r.height];
            })()""")
            native = frame and [frame[k] for k in ('x','y','width','height')]
            stable = bounds and bounds == native and bounds == previous
            previous = bounds
            return bounds if stable else None
        x,y,w,h = wait_until(settled, f'{kind} backdrop did not settle')
        assert .35*width < x < x+w < .65*width and abs(x+w/2-width/2) < 2, (x,w)
        assert evaluate("getComputedStyle(document.querySelector('[data-overexile-guide-frame]')).borderRadius") == '0px'
        tinted_gap(round(x+3),round(y+3),f'{kind} inner corner')
        passthrough(round(x-4),round(y+3),f'Outside {kind} frame')

    def closed(kind):
        state('guide', False, kind)
        tab = 'items' if kind == 'inventory' else 'skills'
        selector = toggle + f'[aria-expanded=false][aria-controls="tabpanel-{tab}"]'
        x, y, w, h = wait_until(lambda: rect(selector), f'{kind} toggle is missing')
        ax, ay = anchors[kind]
        inside_edge = x if kind == 'inventory' else x+w
        assert abs(inside_edge-ax*width) <= 2 and abs(y-ay*height) <= 2, (kind, x, y, w, h)
        assert evaluate('document.querySelectorAll(' + json.dumps(toggle) + ').length') == 1
        passthrough(width // 2, height // 2, f'Game center with {kind} folded')

        def only_toggle():
            body = snapshot()
            return not body.get('guide_frame') and all(covered(body[field], x + w/2, y + h/2) and all(
                x-2 <= r['x'] and y-2 <= r['y'] and
                r['x']+r['width'] <= x+w+2 and r['y']+r['height'] <= y+h+2
                for r in body[field]) for field in ('rects', 'panel_rects'))
        wait_until(only_toggle, f'Folded {kind} retained areas outside its toggle')

    def open_guide(kind):
        click(toggle + '[aria-expanded=false]')
        state('guide', False, kind)
        tab = 'items' if kind == 'inventory' else 'skills'
        wait_until(lambda: rect(toggle + '[aria-expanded=true]') and evaluate(active_tab) == tab,
                   f'{kind} toggle did not open the SolvedExile {tab} tab')
        check_game_foreground(f'Opening the {tab} guide')

    def checked_click(selector):
        # Observe browser delivery independently from the XWayland fixture.
        evaluate("""(() => {
          window.__guideTrustedClick = false;
          document.addEventListener('click', e => {
            window.__guideTrustedClick = e.isTrusted && !!e.target.closest(SELECTOR);
          }, {capture: true, once: true});
        })()""".replace('SELECTOR', json.dumps(selector)))
        click(selector)
        wait_until(lambda: evaluate('window.__guideTrustedClick'), f'Trusted click missed {selector}')

    def attr(selector, name):
        return evaluate('document.querySelector(' + json.dumps(selector) + ')?.getAttribute(' +
                        json.dumps(name) + ')')

    def center(bounds):
        x, y, w, h = bounds
        return round(x + w / 2), round(y + h / 2)

    def visible_control(selector):
        bounds = rect(selector)
        if not bounds:
            return False
        x,y,w,h = bounds
        body = snapshot()
        return all(covered(body[key], px, py) for key in ('rects','panel_rects')
                   for px in (x+2,x+w-2) for py in (y+2,y+h-2))

    def inspector(control, name, detail_control):
        checked_click(control)
        back = 'button[data-overexile-guide-back]'
        details = 'document.querySelector("[data-overexile-guide-detail]")?.innerText'
        wait_until(lambda: rect(back) and name in (evaluate(details) or ''), f'Missing {name} inspector')
        bounds = wait_until(lambda: rect(test_id(detail_control)), f'Missing {name} inspector control')
        point = center(bounds)
        wait_until(lambda: all(covered(snapshot()[key], *point) for key in ('rects', 'panel_rects')),
                   f'{name} inspector control has no native input or visual region')
        # Qt WebEngine can retain a previous opaque button underneath a newly
        # translucent Stash row. Mark the real Edit button with a distinctive
        # color and observe the compositor output both before and after Back.
        def marker_pixels():
            x, y, w, h = bounds
            patch = screenshot().crop(tuple(map(round, (x, y, x+w, y+h))))
            return sum(n for n, (r, g, b) in patch.getcolors(patch.width * patch.height)
                       if r > 190 and g < 70 and b > 140)
        mark_edit = detail_control == 'inspector-item-edit'
        if mark_edit:
            assert marker_pixels() == 0
            evaluate("""document.querySelector('[data-testid=inspector-item-edit]')
                     .style.setProperty('background', '#ff00cc', 'important')""")
            wait_until(lambda: marker_pixels() > 40, 'The real Edit button marker did not paint')
        if detail_control == 'inspector-gem-level':
            click(test_id(detail_control))
            type_in_guide()
            wait_until(lambda: evaluate("document.querySelector('[data-testid=inspector-gem-level]').value") == "2",
                       'Typing did not reach the selected gem level')
        checked_click(back)
        wait_until(lambda: not rect(back) and rect(control), f'Back did not return from {name} to its guide')
        check_game_foreground(f'Returning from {name} to its guide')
        if mark_edit:
            wait_until(lambda: marker_pixels() == 0, 'Inspector pixels remained over the selected Stash row')
            evaluate("""document.querySelector('[data-testid=inspector-item-edit]')
                     ?.style.removeProperty('background')""")

    def gap(selector, label):
        # Equipment and Stash can sit in different columns or on either side
        # of other gear sections. Pick a visible gap between adjacent cards.
        point = evaluate("""(() => {
          const frame = document.querySelector('[data-overexile-guide-frame]').getBoundingClientRect();
          const cards = [...new Set([...document.querySelectorAll(SELECTOR)].map(e => e.closest('section')))]
            .filter(Boolean).map(e => e.getBoundingClientRect()).filter(r => r.width && r.height);
          const gaps = [];
          for (const a of cards) for (const b of cards) {
            const top = Math.max(a.top,b.top), bottom = Math.min(a.bottom,b.bottom);
            const left = Math.max(a.left,b.left), right = Math.min(a.right,b.right);
            if (a.right+2 < b.left && top < bottom)
              gaps.push({size:b.left-a.right, x:(a.right+b.left)/2, y:(top+bottom)/2});
            if (a.bottom+2 < b.top && left < right)
              gaps.push({size:b.top-a.bottom, x:(left+right)/2, y:(a.bottom+b.top)/2});
          }
          const gap = gaps.sort((a,b) => a.size-b.size).find(({x,y}) =>
            x > frame.left && x < frame.right && y > frame.top && y < frame.bottom &&
            !cards.some(r => r.left <= x && x < r.right && r.top <= y && y < r.bottom));
          return gap && [gap.x, gap.y];
        })()""".replace('SELECTOR', json.dumps(selector)))
        assert point, f'The site has no visible {label} gap'
        tinted_gap(*map(round, point), label)

    click(test_id('desk-builds-button'))
    click(test_id('browse-place-builds'))
    click('[data-build-key="local:b_guide_fixture"] ' + test_id('builds-load'))
    wait_until(lambda: (snapshot().get('build') or {}).get('nodes') == [56651],
               'The real planner did not calculate the isolated Ranger build', 25)
    state('game', True)
    # Return from the Library to the fullscreen game before opening its panels.
    click_game(1900, 900)
    check_game_foreground('Returning to the passive tree')
    passthrough(width // 2, height // 2, 'Initial passive tree')
    assert evaluate("typeof window.__overexile.setGamePanel === 'function'"), 'Guide context API is missing'

    items_button = toggle + '[aria-controls="tabpanel-items"]'
    skills_button = toggle + '[aria-controls="tabpanel-skills"]'
    context('inventory', opposite_edge=.35)
    closed('inventory')
    open_guide('inventory')
    boot = '#tabpanel-items ' + test_id('items-text-row-Boots')
    wait_until(lambda: rect(boot) and evaluate('document.querySelector(' + json.dumps(boot) + ")?.innerText.includes('Quiet Tracks')"),
               'The Items guide did not show the equipped fixture boots')
    centered_frame('Inventory')
    stash = '#tabpanel-items ' + test_id('items-section-stash')
    wait_until(lambda: attr(stash, 'aria-expanded') == 'false', 'Stash should start collapsed')
    checked_click(stash)
    wait_until(lambda: attr(stash, 'aria-expanded') == 'true', 'The player could not expand Stash')
    def item_scroll():
        return evaluate("""(() => {
            const column=document.querySelector('[data-overexile-guide-pane] [data-items-col=gear]');
            const port=column?.parentElement, row=port?.querySelector('[data-testid=items-text-stash]')?.lastElementChild;
            if (!row) return null;
            const r=port.getBoundingClientRect(), b=row.getBoundingClientRect();
            return {x:r.left+port.clientLeft+port.clientWidth+3,y:r.top+r.height/2,
                    max:port.scrollHeight-port.clientHeight,top:port.scrollTop,last:[b.x+b.width/2,b.y+b.height/2]};
        })()""")
    wait_until(lambda: snapshot()['guide_frame']['height'] >= height-32 and item_scroll()['max'] > 0,
               'A long Items guide did not expand to the available game height')
    scroll = item_scroll()
    assert all(covered(snapshot()[field],scroll['x'],scroll['y']) for field in ('rects','panel_rects')), scroll
    for direction in (1, -1):
        for _ in range(12):
            scroll_at(round(scroll['x']),round(scroll['y']), 12*direction)
            scroll = item_scroll()
            if (direction > 0 and scroll['top'] >= scroll['max']-1) or (direction < 0 and scroll['top'] <= 1):
                break
        if direction > 0:
            assert scroll['top'] >= scroll['max']-1 and covered(snapshot()['rects'], *scroll['last']), scroll
        else:
            assert scroll['top'] <= 1, scroll
    checked_click(stash)
    wait_until(lambda: attr(stash, 'aria-expanded') == 'false', 'Stash could not be folded after scrolling')
    context('inventory', opposite_edge=.44)
    wait_until(lambda: snapshot()['guide_frame']['width'] < 530, 'Items did not narrow with the side panels')
    wait_until(lambda: visible_control(test_id('library-paste-item')), 'Wrapped item toolbar clipped its Paste button')
    context('inventory', opposite_edge=.35)
    doll = '#tabpanel-items ' + test_id('items-view-doll')
    checked_click(doll)
    wait_until(lambda: attr(doll, 'aria-pressed') == 'true', 'Paper doll did not switch on')
    check_game_foreground('Changing the Items guide view')
    checked_click('#tabpanel-items ' + test_id('items-view-list'))
    wait_until(lambda: rect(boot), 'The equipped list did not return')
    gap('#tabpanel-items [data-testid^="items-section-"]', 'Gap between gear sections')
    old_boot = center(wait_until(lambda: rect(boot), 'The Boots row disappeared after the gap click'))
    # Crossing from the game generates a Wayland pointer enter. Follow it
    # with motion within the row, as a physical pointer does on hover.
    move_pointer(old_boot[0] - 5, old_boot[1])
    time.sleep(.08)
    move_pointer(*old_boot)
    tooltip = '[data-testid="item-hover-tooltip"][role="tooltip"]'
    def hover_shown():
        return evaluate("""(() => {
          const t = document.querySelector(SELECTOR);
          if (!t?.innerText.includes('Quiet Tracks') || getComputedStyle(t).pointerEvents !== 'none') return null;
          const r = t.getBoundingClientRect();
          return r.width > 0 && r.height > 0 ? [r.x, r.y, r.width, r.height] : null;
        })()""".replace('SELECTOR', json.dumps(tooltip)))
    tip = wait_until(hover_shown, 'Hovering the equipped boots did not show their tooltip')
    def tooltip_painted():
        x, y, w, h = tip
        body, frame = snapshot(), screenshot()
        for px in range(round(x)+4, round(x+w)-4, 16):
            for py in range(round(y)+4, round(y+h)-4, 16):
                if (0 <= px < width and 0 <= py < height and covered(body['panel_rects'], px, py)
                        and not covered(body['rects'], px, py) and frame.getpixel((px, py)) != game_color):
                    return True
        return False
    wait_until(tooltip_painted, 'The native overlay did not paint the tooltip outside its input regions')
    inspector(boot, 'Quiet Tracks', 'inspector-item-edit')
    passthrough(2370, 1080, 'Native inventory')
    screenshot().save(root / 'qa-guide-inventory.png')

    # Changing game panels while Items is expanded must drop its previous
    # native masks before the next guide receives any input.
    context('skills', opposite_edge=.65)
    closed('skills')
    passthrough(*old_boot, 'Former equipped Boots row')
    open_guide('skills')
    gem = '#tabpanel-skills ' + test_id('skills-group-open-0')
    wait_until(lambda: rect(gem) and evaluate('document.querySelector(' + json.dumps(gem) + ")?.innerText.includes('Lightning Arrow')"),
               'The Skills guide did not show the fixture gem')
    centered_frame('Skills')
    def stacked_skills():
        return evaluate("""(() => {
            const lists = [...document.querySelectorAll('#tabpanel-skills [data-skills-cols]')];
            const names = lists.flatMap(list => [...list.querySelectorAll('[data-head-skill]')].map(el => el.textContent));
            const expected = ['Lightning Arrow', 'Entangle', 'Volcano', 'Frost Bomb', 'Ravenous Swarm', 'Bonestorm'];
            return expected.every((name, i) => names[i] === name) && lists.every(list => {
                const cards = [...list.querySelectorAll(':scope > [data-group-row]')].map(el => el.getBoundingClientRect());
                const bounds = list.getBoundingClientRect();
                return cards.every((r, i) => Math.abs(r.left - bounds.left) <= 1 &&
                    r.width >= bounds.width - 2 && (!i || (r.top >= cards[i - 1].bottom - 1 &&
                    r.top - cards[i - 1].bottom <= 16)));
            });
        })()""")

    wait_until(stacked_skills, 'Skill groups must stack vertically at the width of the guide')
    door = '#tabpanel-skills ' + test_id('skill-set-door')
    original_top = rect(door)[1]
    for stage, first_skill in [(2, 'Spark'), (1, 'Lightning Arrow')]:
        checked_click(door)
        checked_click(test_id(f'skillset-rail-{stage}'))
        wait_until(lambda: evaluate("document.querySelector('#tabpanel-skills [data-head-skill]')?.textContent")
                   == first_skill, f'The game guide did not switch to {first_skill}')
        expected_id = 'Metadata/Items/Gems/SkillGem' + first_skill.replace(' ', '')
        wait_until(lambda: ((snapshot().get('build') or {}).get('skills') or [{}])[0].get('id') == expected_id,
                   f'The native Gemcutting export did not switch to {first_skill}', 25)
        if stage == 1:
            entangle = next(skill for skill in snapshot()['build']['skills']
                            if skill['id'] == 'Metadata/Items/Gem/SkillGemEntangle')
            assert 'Metadata/Items/Gems/SupportGemArcaneTempo' in entangle['support_skills']
        assert rect(door)[1] == original_top, 'Switching skill sets moved the dropdown'
    # With just Skills open, the wider popup crosses the site's two-column
    # breakpoint. Check the actual cards and native regions at that width.
    evaluate("window.__overexile.setGamePanel({kind:'skills',anchor:[.341,.836],edge:.345})")
    wait_until(lambda: snapshot()['guide_frame']['width'] >= 768, 'Skills guide did not widen')
    wait_until(stacked_skills, 'Every skill must remain full-width when the site lays out two columns')
    entangle = '#tabpanel-skills ' + test_id('skills-group-open-1')
    wait_until(lambda: visible_control(entangle), 'Entangle has no native hit or paint region')
    context('skills', opposite_edge=.65)
    wait_until(lambda: evaluate("""(() => {
        const list = document.querySelector('[data-testid=skills-orrery] [data-skills-list]')?.parentElement;
        return list && list.scrollHeight <= list.clientHeight + 1;
    })()"""), 'The short skill list did not fit below its toolbar')
    support = '#tabpanel-skills ' + test_id('skills-text-gem-name-0-1')
    assert evaluate('document.querySelector(' + json.dumps(support) + ")?.innerText.includes('Scattershot')")
    weapon_set = '#tabpanel-skills ' + test_id('skills-group-ws-0-2')
    assert attr(weapon_set, 'aria-pressed') == 'true'
    checked_click(weapon_set)
    wait_until(lambda: attr(weapon_set, 'aria-pressed') == 'false', 'Gem weapon-set selection did not change')
    check_game_foreground('Choosing a skill weapon set')
    checked_click(weapon_set)
    wait_until(lambda: attr(weapon_set, 'aria-pressed') == 'true', 'Gem weapon set was not restored')
    gap('#tabpanel-skills [data-testid^="skills-group-open-"]', 'Gap between gem cards')
    menu = '#tabpanel-skills ' + test_id('skills-card-menu-0')
    checked_click(menu)
    full_dps = '[role=menu] ' + test_id('skills-menu-fulldps-0')
    wait_until(lambda: rect(full_dps), 'The skill group menu did not appear')
    prior = attr(full_dps, 'aria-checked')
    assert prior in ('true', 'false')
    checked_click(full_dps)
    wait_until(lambda: attr(full_dps, 'aria-checked') == ('false' if prior == 'true' else 'true'),
               'The skill menu checkbox did not update')
    checked_click(menu)
    wait_until(lambda: not rect(full_dps), 'The skill menu did not close')
    inspector(gem, 'Lightning Arrow', 'inspector-gem-level')
    passthrough(260, 540, 'Native skills panel')
    screenshot().save(root / 'qa-guide-skills.png')

    for left, right, edge in ((.72, 1., .72), (0., .19, .19)):
        anchor = [.58, .86]
        picker = {'kind': 'skills', 'anchor': anchor, 'edge': edge,
                  'gemcutting_space': [left, right]}
        evaluate('window.__overexile.setGamePanel(' + json.dumps(picker) + ')')
        launcher = 'button[data-overexile-guide-toggle="skills"]'
        def footer_button():
            bounds = rect(launcher)
            return (bounds and abs(bounds[0] - anchor[0] * width) <= 2 and
                    abs(bounds[1] - anchor[1] * height) <= 2 and visible_control(launcher))
        wait_until(footer_button, 'Skills button does not sit beside the gem search box')
        checked_click(launcher)
        wait_until(lambda: attr(launcher, 'aria-expanded') == 'false' and not snapshot().get('guide_frame'),
                   'Gemcutting button did not close the Skills guide')
        passthrough(width // 2, round(.88 * height), 'Native gem search field')
        checked_click(launcher)
        def beside_picker():
            frame = snapshot().get('guide_frame')
            return (frame and frame['y'] < height / 2 and frame['x'] >= left * width - 1 and
                    frame['x'] + frame['width'] <= right * width + 1)
        wait_until(beside_picker, 'Skills guide overlaps the native Gemcutting window')
        wait_until(stacked_skills, 'Gemcutting must show every skill group in planner order')
        wait_until(lambda: visible_control(entangle), 'Gemcutting clipped the Entangle row')
        assert evaluate("""(() => {
            const list = document.querySelector('#tabpanel-skills [data-skills-list]');
            const label = list.querySelector('[data-testid="skills-group-label-0"]');
            const names = [...list.querySelectorAll('[data-head-skill], [data-gem-name]'), label];
            return label.textContent.includes('clearing large packs') &&
                names.every(el => el.clientWidth > 0 && el.scrollWidth <= el.clientWidth + 1 &&
                                  el.scrollHeight <= el.clientHeight + 1) &&
                list.parentElement.scrollWidth <= list.parentElement.clientWidth + 1;
        })()"""), 'Gem names and group labels must fit without horizontal scrolling'
        x, y, w, h = rect(launcher)
        for field in ('rects', 'panel_rects'):
            for r in snapshot()[field]:
                beside = r['x'] >= left * width - 1 and r['x'] + r['width'] <= right * width + 1
                on_button = (x-1 <= r['x'] and r['x']+r['width'] <= x+w+1 and
                             y-1 <= r['y'] and r['y']+r['height'] <= y+h+1)
                assert beside or on_button, 'Guide captures clicks or paints over Gemcutting'
        passthrough(width // 2, height // 2, 'Gemcutting grid')
        inspector(gem, 'Lightning Arrow', 'inspector-gem-level')

    context('skills', opposite_edge=.65)
    click(toggle + '[aria-expanded=true]')
    closed('skills')
    context(None)
    state('game', True)
    assert evaluate(active_tab) == 'tree' and not rect(toggle)
    passthrough(width // 2, height // 2, 'Restored passive tree')

    # Preserve both the explicit full-planner preference and its previous
    # site tab when the native panel disappears while its guide is expanded.
    click('[data-overexile-mode-switch][aria-checked=true]')
    state('planner', True)
    click('header:is([data-testid=desk-toolbar],.desk-toolbar) [data-desk-view=config]')
    # The real site builds its full Config index on first entry.
    state('planner', False, timeout=25)
    context('inventory')
    closed('inventory')
    open_guide('inventory')
    context(None)
    state('planner', False)
    wait_until(lambda: evaluate(active_tab) == 'config' and not rect(toggle),
               'Closing Inventory did not restore the prior Config tab')
    whole = [{'x': 0, 'y': 0, 'width': width, 'height': height}]
    assert snapshot()['rects'] == snapshot()['panel_rects'] == whole

    context('skills', both=True)
    def dual_buttons(open_button=None):
        for selector, kind in ((items_button, 'inventory'), (skills_button, 'skills')):
            expanded = 'true' if selector == open_button else 'false'
            x,y,w,h = wait_until(lambda: rect(selector + f'[aria-expanded={expanded}]'),
                                 f'{kind} button is missing while both game panels are open')
            px = x if kind == 'inventory' else x+w
            assert abs(px-anchors[kind][0]*width) <= 2 and abs(y-anchors[kind][1]*height) <= 2
            wait_until(lambda: visible_control(selector), f'Native regions missed the {kind} button')
        if not open_button:
            wait_until(lambda: len(snapshot()['rects']) == 2 and not snapshot().get('guide_frame'),
                       'A folded guide kept input beyond the two visible buttons')

    dual_buttons()
    for button, kind, tab, control in ((items_button, 'inventory', 'items', boot),
                                       (skills_button, 'skills', 'skills', gem),
                                       (items_button, 'inventory', 'items', boot)):
        checked_click(button)
        state('guide', False, kind)
        dual_buttons(button)
        wait_until(lambda: evaluate(active_tab) == tab and rect(control), f'Missing switched {tab} content')
        check_game_foreground(f'Switching to the {tab} guide')
    checked_click(items_button)
    dual_buttons()
    assert evaluate(active_tab) == 'config'
    old_skills = center(rect(skills_button))
    context('inventory')
    closed('inventory')
    passthrough(*old_skills, 'Closed Skills launcher')
    context(None)
    state('planner', False)
    click('[data-overexile-mode-switch][aria-checked=false]')
    state('game', True)
    click_game(1900, 900)
    check_game_foreground('Returning to the passive tree before opening both panels')
    context('skills', both=True, tree=True)
    state('game', True)
    wait_until(lambda: visible_control(items_button) and visible_control(skills_button),
               'The passive overlay is missing the side panel buttons')
    press_launcher(rect(skills_button))
    state('guide', False, 'skills')
    check_game_foreground('Opening Skills over the passive tree')
    checked_click(skills_button)
    state('game', True)
    assert evaluate(active_tab) == 'tree'
    search_with_launchers()
    state('game', True)
    passthrough(1900, 900, 'The passive tree after search')
    check_game_foreground('Returning from search to the game')
    context(None)

    print('GUIDES real Items and Skills, both launchers, fullscreen focus, Ctrl+K, native click-through and tab restoration passed', flush=True)
