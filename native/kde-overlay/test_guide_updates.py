"""Exercise guide subscriptions through real planner controls in private KWin."""

import base64
import hashlib
import json
from pathlib import Path
import xml.etree.ElementTree as ET
import zlib


def exercise(*, evaluate, snapshot, wait_until, click, rect, keys, copy, requests, send, navigation_state, screenshot, root):
    url = 'https://mobalytics.gg/poe-2/profile/p4wnyhof/builds/plant-druid-perfected'
    personal_name = 'Private named campaign'
    title = 'Private campaign guide'
    target = {'kind': 'full'}
    xml = Path('tests/fixtures/full-guide.xml').read_text()
    changed_xml = xml.replace('Full guide memo', 'Updated campaign notes').replace('Late Gear', 'Updated Gear')
    original_notes = ET.fromstring(xml).findtext('Notes')
    updated_notes = ET.fromstring(changed_xml).findtext('Notes')

    def code(source, source_url=url):
        # Match the native loader's IPC contract: its PoB already contains the source URL.
        root = ET.fromstring(source)
        notes = root.find('Notes')
        assert notes is not None and notes.text
        notes.text = source_url + '\n\n' + notes.text
        return base64.urlsafe_b64encode(zlib.compress(ET.tostring(root, encoding='utf-8'))).decode()

    original = hashlib.sha256(xml.encode()).hexdigest()
    updated = hashlib.sha256(changed_xml.encode()).hexdigest()
    track_button = '[data-overexile-track-guide]'
    def open_loadouts():
        click('[data-testid="desk-build-menu-button"]')
        click('[data-testid="desk-loadout"]')
    save = '[data-testid="desk-save"]'

    def state():
        current = evaluate("""(() => {
          const pre = 'solved_exile_poe2_';
          const a = JSON.parse(sessionStorage.getItem(pre+'active_build'));
          const model = sessionStorage.getItem(pre+'model_v1');
          const sel = q => document.querySelector(q);
          const records = Object.keys(localStorage).filter(k => k.startsWith('overexile:tracked-guide:v1:'));
          const r = a && JSON.parse(localStorage.getItem('overexile:tracked-guide:v1:'+pre+':'+a.scope+':'+a.id));
          return {id:a?.id, name:a?.name, source:a?.sourceValue, model,
            loadout:sel('[data-testid=build-loadout-name]')?.textContent,
            tone:sel('[data-testid=desk-save]')?.dataset.tone, records:records.length, tracked:r,
            button:sel('[data-overexile-track-guide]')?.textContent,
            status:sel('[data-overexile-guide-tracking-status]')?.textContent,
            changes:sel('[data-overexile-guide-changes]')?.innerText,
            notice:sel('[data-overexile-guide-notice]')?.textContent,
            sheet:!!sel('[data-testid=observatory]')?.getClientRects().length,
            gate:!!sel('[data-testid=unsaved-gate-cancel]')?.getClientRects().length};
        })()""")

        if not current:
            return None
        # Independently check the synthetic save, including Solved Exile's compressed form.
        raw = current.pop('model') or '{}'
        if raw.startswith('z1:'):
            raw = zlib.decompress(base64.urlsafe_b64decode(raw[3:] + '==='))
        model = json.loads(raw) or {}
        meta = model.get('meta', {}).get('meta', {})
        display = meta.get('display', {})
        children = meta.get('_poe2', {}).get('notes', {}).get('children', [])
        notes = display.get('notes_markdown', display.get('notes'))
        if notes is None:
            notes = next((row['value'] for row in reversed(children) if row.get('kind') == 'Text'), '')
        current.update(savedSource=model.get('savedSource'), saved=model.get('saved') is True, notes=notes)
        return current

    def expect(label, predicate, timeout=15):
        def matching():
            current = state()
            return current if current and predicate(current) else None

        try:
            return wait_until(matching, label, timeout)
        except AssertionError as error:
            screenshot().save(root / 'qa-guide-update-failure.png')
            raise AssertionError(f'{label}. Planner state {state()}') from error

    def request(action, tracking, source_url=url):
        before = len(requests)
        action()
        wait_until(lambda: len(requests) > before, 'The guide request did not reach the desktop host')
        result = requests[before]
        assert (result['type'], result['game'], result['url'], result.get('tracking')) == (
            'mobalytics-load', 'poe2', source_url, tracking), result
        return result

    def reply(message, data, initial=False):
        method = 'receiveMobalytics' if initial else 'receiveGuideTracking'
        payload = dict(data, game='poe2', request=message['request'])
        evaluate('window.__overexile.' + method + '(' + json.dumps(payload) + ')')

    def type_value(selector, value):
        click(selector)
        keys('Control_L', 'a')
        copy(value)
        keys('Control_L', 'v')
        wait_until(lambda: evaluate('document.querySelector(' + json.dumps(selector) + ').value') == value,
                   'The field did not receive its value')

    def reveal(selector):
        expression = 'document.querySelector(' + json.dumps(selector) + ')'
        try:
            wait_until(lambda: evaluate('!!' + expression), f'Missing control {selector}')
        except AssertionError as error:
            screenshot().save(root / 'qa-guide-update-failure.png')
            visible = evaluate("[...document.querySelectorAll('[role=dialog],[role=tab][aria-selected=true],"
                               "[data-overexile-settings-tab],[data-overexile-guide-tracking-status]')]"
                               ".filter(e=>e.getClientRects().length).map(e=>e.textContent.slice(0,180))")
            raise AssertionError(f'{error}. Visible panels {visible}. Planner state {state()}') from error
        evaluate(expression + '.scrollIntoView({block:"center"})')

    welcome = '[data-testid="first-run-import"]'
    if rect(welcome):
        click(welcome)
    else:
        click('[data-testid="desk-build-menu-button"]')
        click('[data-testid="desk-import-button"]')
    click('[data-overexile-guide] summary')
    type_value('#overexile-guide-url', url)
    initial = request(lambda: click('[data-overexile-guide-load]'), None)
    summary = {'version': 1, 'title': title, 'notes': ['original', None], 'stages': []}
    guide = {'name': title, 'revision': original, 'code': code(xml), 'summary': summary}
    reply(initial, {'title': title, 'selected': 0, 'variants': [guide], 'fullGuide': guide}, initial=True)
    click('[data-overexile-guide-full]')
    expect('The full guide did not open as a fresh draft',
           lambda s: s.get('loadout') == 'Late Gear' and not s.get('id'), 35)
    click('[data-overexile-guide-notice] button')
    click(save)
    type_value('[data-testid="save-dialog-name"]', personal_name)
    local = '[data-testid="save-dialog-dest-local"]'
    assert rect(local), 'The automated planner did not offer a device save'
    if evaluate('document.querySelector(' + json.dumps(local) + ').getAttribute("aria-checked")') != 'true':
        click(local)
    click('[data-testid="save-dialog-name"]')
    keys('Return')
    first = expect('The first save did not link the source in the new device build and its Notes',
                   lambda s: s.get('name') == personal_name and (s.get('tracked') or {}).get('applied') == original
                   and s['notes'] == url + '\n\n' + original_notes)
    build_id = first['id']
    assert first['tracked']['url'] == url and first['tracked']['target'] == target
    assert first['records'] == 1 and first['source'] == first['savedSource']

    click(track_button)
    interval = '[data-overexile-guide-interval]'
    reveal(interval)
    type_value(interval, '1')
    keys('Tab')
    assert evaluate("localStorage.getItem('overexile:guide-check-minutes')") == '1'
    metadata = {'title': title, 'target': target, 'revision': updated,
                'summary': dict(summary, notes=['edited', None])}
    previous_count = len(requests)
    wait_until(lambda: len(requests) > previous_count, 'The one-minute automatic guide check did not run', 75)
    poll = requests[previous_count]
    assert (poll['type'], poll['game'], poll['url'], poll['tracking']) == (
        'mobalytics-load', 'poe2', url, {'target': target, 'includeCode': False}), poll
    reply(poll, metadata)
    expect('The toolbar did not offer the new revision',
           lambda s: s['tracked']['latest'] == updated and s['button'] == 'Update guide')

    preview = '[data-overexile-guide-preview]'
    reveal(preview)
    peek = request(lambda: click(preview), {'target': target, 'includeCode': False})
    reply(peek, metadata)
    expect('Viewing publisher notes changed the current build',
           lambda s: 'Guide notes changed' in (s.get('changes') or '') and s['tracked']['applied'] == original
           and s['id'] == build_id and s['notes'] == first['notes'])

    click('[data-testid="settings-sheet-close"]')
    open_loadouts()
    click('[data-testid="build-loadout-option-exact:Early Gear"]')
    expect('The open build was not dirty before testing cancellation',
           lambda s: s['loadout'] == 'Early Gear' and s['tone'] == 'live')

    def start_update(data, source):
        fetch = request(lambda: click(track_button), {'target': target, 'includeCode': True})
        # Watch rendered frames, including the time before the unsaved-edits prompt.
        evaluate("""(() => {
          window.__testGuideChoices = false;
          function frame() {
            const choices = document.querySelector('[data-testid=import-destination]');
            if (choices?.getClientRects().length && getComputedStyle(choices).visibility === 'visible')
              window.__testGuideChoices = true;
            if (document.querySelector('[data-overexile-track-guide]')?.disabled)
              requestAnimationFrame(frame);
          }
          frame();
        })()""")
        reply(fetch, dict(data, code=code(source)))

    def update_dirty_build():
        start_update(metadata, changed_xml)
        expect('Replacing the edited build did not open the planner’s unsaved-changes dialog',
               lambda s: s['gate'], 15)
        assert not evaluate('window.__testGuideChoices'), 'Update guide exposed the manual destination picker'

    update_dirty_build()
    click('[data-testid="unsaved-gate-cancel"]')
    expect('Cancel changed the open build or consumed its update', lambda s: s['id'] == build_id
           and s['loadout'] == 'Early Gear' and s['notes'] == first['notes'] and s['button'] == 'Update guide'
           and s['tracked']['applied'] == original and not s['sheet'])
    update_dirty_build()
    keys('Escape')
    expect('Escape left the automated importer blocking the edited guide',
           lambda s: not s['gate'] and not s['sheet'] and s['button'] == 'Update guide'
           and s['id'] == build_id and s['loadout'] == 'Early Gear' and s['tracked']['applied'] == original, 5)

    # An independent writer can save the same row while the prompt is open.
    # Use a second database connection so the original tab keeps its old pointer.
    def concurrent_save(replacement):
        evaluate("""(() => {
          window.__writerDone = false;
          const req = indexedDB.open('solved_exile_local_builds_v1');
          req.onsuccess = () => {
            const db = req.result, tx = db.transaction('libraries','readwrite');
            const store = tx.objectStore('libraries'), key = 'solved_exile_poe2_builds_v1';
            const get = store.get(key);
            get.onsuccess = () => {
              const row = get.result.rows.find(r => r.id === %s);
              const code = %s;
              if (code) {
                window.__originalBytes = row.codeBytes;
                window.__writerBytes = new Uint8Array([1,...new TextEncoder().encode(code)]);
                row.codeBytes = window.__writerBytes;
              } else {
                window.__writerPreserved = row.codeBytes.length === window.__writerBytes.length &&
                  row.codeBytes.every((byte,i)=>byte===window.__writerBytes[i]);
                row.codeBytes = window.__originalBytes;
              }
              store.put(get.result,key);
            };
            tx.oncomplete = () => { db.close(); window.__writerDone = true; };
          };
        })()""" % (json.dumps(build_id), json.dumps(replacement)))
        wait_until(lambda: evaluate('window.__writerDone'), 'Fixture library write did not finish')

    update_dirty_build()
    concurrent_save(code(xml.replace('Full guide memo', 'Other tab save')))
    click('[data-testid="unsaved-gate-save"]')
    expect('A stale Save then load did not stop before writing to the library',
           lambda s: not s['gate'] and not s['sheet'] and s['button'] == 'Update guide'
           and s['loadout'] == 'Early Gear' and s['tracked']['applied'] == original)
    concurrent_save(None)
    assert evaluate('window.__writerPreserved'), 'Save then load overwrote the other tab’s save'
    update_dirty_build()
    click('[data-testid="unsaved-gate-discard"]')

    def saved_update(s):
        return (s.get('id') == build_id and s.get('name') == personal_name and s.get('loadout') == 'Updated Gear'
                and s['notes'] == url + '\n\n' + updated_notes
                and s['saved'] and s['tone'] == 'quiet' and s['source'] == s['savedSource']
                and s['source'] != first['source'])

    result = expect('The guide update did not persist in the original device build',
                    lambda s: saved_update(s) and (s.get('tracked') or {}).get('applied') == updated, 45)
    assert result['records'] == 1 and result['tracked']['latest'] == updated
    assert result['tracked']['id'] == first['tracked']['id']
    wait_until(lambda: ((snapshot() or {}).get('build') or {}).get('id') == build_id,
               'The overlay lost the updated guide after saving it')
    screenshot().save(root / 'qa-guide-update.png')

    def undo_update(loadout, settings=False):
        previous_requests = len(requests)
        undo = ('[data-overexile-guide-settings]' if settings else '[data-overexile-guide-notice]') + ' [data-overexile-guide-undo]'
        reveal(undo)
        click(undo)
        expect('Undo did not recover the saved guide under the original name and ID',
               lambda s: s['id'] == build_id and s['name'] == personal_name and s['loadout'] == loadout
               and s['notes'] == first['notes'] and s['tone'] == 'quiet' and s['button'] == 'Update guide'
               and s['tracked']['applied'] == original and s['tracked']['latest'] == updated, 35)
        assert len(requests) == previous_requests, 'Undo contacted the publisher'
        assert not evaluate('window.__testGuideChoices'), 'Undo exposed the manual destination picker'

    # Discard keeps the original save. Save then load must keep the personal stage edit.
    undo_update('Late Gear')
    open_loadouts()
    click('[data-testid="build-loadout-option-exact:Early Gear"]')
    update_dirty_build()
    click('[data-testid="unsaved-gate-save"]')
    expect('Save then load did not save the updated guide', lambda s: saved_update(s) and s['button'] == 'Guide', 35)
    navigation_before, _ = navigation_state()
    send('script', script="location.reload()")
    wait_until(lambda: navigation_state()[0] > navigation_before and navigation_state()[1],
               'Reload before Undo did not finish', 35)
    send('ready', ready=True)
    expect('The saved update did not survive a reload', lambda s: saved_update(s) and s['button'] == 'Guide', 35)
    click(track_button)
    undo_update('Early Gear', settings=True)
    fresh = hashlib.sha256(b'Changed after the preview').hexdigest()
    latest = dict(metadata, revision=fresh, summary=dict(summary, title='New guide title'))
    start_update(latest, changed_xml)
    expect('Applying a newer revision did not save its own summary',
           lambda s: saved_update(s) and s['button'] == 'Guide' and s['tracked']['applied'] == fresh, 35)
    click(track_button)
    expect('A stale preview replaced the latest summary',
           lambda s: 'Guide title changed' in (s.get('changes') or '') and 'Guide notes changed' not in s['changes'])
    click('[data-testid="settings-sheet-close"]')

    previous_navigation, _ = navigation_state()
    before_reload = len(requests)
    # Simulate a build arriving on a profile without its cached subscription.
    # A successful reload has only the planner's actual saved Notes to restore it.
    send('script', script="""(() => {
      for (const key of Object.keys(localStorage))
        if (key.startsWith('overexile:tracked-guide:v1:')) localStorage.removeItem(key);
      location.reload();
    })()""")
    def reloaded():
        navigation, ready = navigation_state()
        return navigation > previous_navigation and ready

    # The native host only accepts ready after loading the new document.
    wait_until(reloaded, 'The reloaded private planner did not produce a native layout', 35)
    send('ready', ready=True)

    def recovered(s):
        nonlocal before_reload
        for check in requests[before_reload:]:
            assert (check['type'], check['game'], check['url'], check['tracking']) == (
                'mobalytics-load', 'poe2', url, {'target': {'kind': 'preferred'}, 'includeCode': False}), check
            reply(check, metadata)
            before_reload += 1
        record = s.get('tracked') or {}
        return saved_update(s) and record.get('url') == url and record.get('applied') == updated

    expect('The saved Notes did not recreate the tracking link after cache loss and reload', recovered, 35)
    # The real site's device library now uses IndexedDB. Count the stored rows
    # so a fresh copy with the same visible name would also fail this check.
    evaluate("""(() => {
      const open = indexedDB.open('solved_exile_local_builds_v1');
      open.onsuccess = () => {
        const db = open.result, query = db.transaction('libraries').objectStore('libraries').getAll();
        query.onsuccess = () => {
          window.__testGuideLibrary = query.result.flatMap(group => group.rows.map(row => [row.id,row.name]));
          db.close();
        };
      };
    })()""")
    wait_until(lambda: evaluate('Array.isArray(window.__testGuideLibrary)'), 'The saved device library was unavailable')
    assert evaluate('window.__testGuideLibrary') == [[build_id, personal_name]]

    click(track_button)
    track_url = '[data-overexile-track-url]'
    reveal(track_url)
    assert evaluate('document.querySelector(' + json.dumps(track_url) + ').value') == url
    previous_count = len(requests)
    wait_until(lambda: len(requests) > previous_count, 'Polling did not restart from the URL in Notes', 75)
    poll = requests[previous_count]
    assert (poll['type'], poll['game'], poll['url'], poll['tracking']) == (
        'mobalytics-load', 'poe2', url, {'target': target, 'includeCode': False}), poll
    later = hashlib.sha256(b'Later revision').hexdigest()
    reply(poll, dict(metadata, revision=later))
    expect('The restored subscription did not detect the next publisher revision',
           lambda s: s['button'] == 'Update guide' and s['tracked']['applied'] == updated
           and s['tracked']['latest'] == later)

    click('[data-testid="settings-sheet-close"]')
    final_notes = updated_notes.replace('Updated Gear', 'Final Gear')
    start_update(dict(metadata, revision=later), changed_xml.replace('Updated Gear', 'Final Gear'))
    expect('One click did not replace and save the clean guide in place',
           lambda s: s.get('id') == build_id and s.get('name') == personal_name and s.get('loadout') == 'Final Gear'
           and s['saved'] and s['tone'] == 'quiet' and s['button'] == 'Guide' and s['tracked']['applied'] == later
           and s['notes'] == url + '\n\n' + final_notes and not s['gate'] and not s['sheet'], 35)
    assert not evaluate('window.__testGuideChoices'), 'A clean update showed the manual destination picker'
    screenshot().save(root / 'qa-guide-one-click.png')
    click(track_button)
    controls = '[data-overexile-guide-settings] > div > button'
    reveal(controls)
    stop_index = evaluate('[...document.querySelectorAll(' + json.dumps(controls)
                          + ')].findIndex(b => b.textContent === "Stop tracking")')
    assert stop_index >= 0
    click(f'{controls}:nth-of-type({stop_index+1})')
    detached = expect('Stopping tracking did not remove only the source URL from the saved build',
                      lambda s: s['records'] == 0 and s['id'] == build_id and s['notes'] == final_notes)

    def returned_to_guide_settings():
        return rect(track_url) and evaluate('document.activeElement === document.querySelector('
                                            + json.dumps(track_url) + ')')
    wait_until(returned_to_guide_settings, 'Unlink did not return to OverExile guide settings')

    new_url = 'https://pobb.in/PrivateCampaignFixture'
    reveal(track_url)
    type_value(track_url, new_url)
    lookup = request(lambda: keys('Return'), {'target': {'kind': 'preferred'}, 'includeCode': False}, new_url)
    manual = {'title': 'Alternate private guide', 'target': target, 'revision': original}
    reply(lookup, manual)
    linked = expect('Manual linking changed the character or failed to offer Apply guide',
                    lambda s: s['id'] == build_id and s['loadout'] == detached['loadout']
                    and s['notes'] == new_url + '\n\n' + final_notes and (s.get('tracked') or {}).get('url') == new_url
                    and s['button'] == 'Apply guide')
    assert linked['tracked']['applied'] is None and linked['tracked']['id'] != first['tracked']['id']
    wait_until(returned_to_guide_settings, 'Link did not return to OverExile guide settings')
    click('[data-testid="settings-sheet-close"]')
    apply_manual = request(lambda: click(track_button), {'target': target, 'includeCode': True}, new_url)
    reply(apply_manual, dict(manual, code=code(xml, new_url)))
    expect('Applying the manually linked guide did not update the same saved build',
           lambda s: s['id'] == build_id and s['name'] == personal_name and s['tone'] == 'quiet'
           and s['loadout'] == 'Late Gear' and s['notes'] == new_url + '\n\n' + original_notes
           and s['tracked']['applied'] == original, 40)
    print('GUIDE UPDATES verified first-save linking, preview, scheduled checks, cancellation, concurrent saves, '
          'in-place update, undo after discard and save, restart, recovery from Notes and relinking', flush=True)
