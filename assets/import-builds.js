function importPlannerBuilds({game,force,preserveActive,run}, incoming) {
  const home='/'+game;
  const eligible=()=>location.origin==='https://app.solvedexile.com' && window.top===window &&
    (location.pathname===home || location.pathname===home+'/');
  if (!eligible()) return;
  const prefix=game==='poe1'?'solved_exile_':'solved_exile_poe2_';
  const localPrefix=game==='poe1'?'overexile:poe1:':'overexile:';
  const marker=localPrefix+'firefox-import-v1', pending=localPrefix+'initial-build-pending';
  const key=prefix+'builds_v1', activeKey=prefix+'active_build';
  const limit=2*1024*1024;
  window.__overexileImportError='';

  function fail(error) {
    window.__overexileImportError=error instanceof Error && error.name==='BuildImportError'?error.message:
      'Browser build import could not complete. Check the planner’s available storage.';
  }
  function reject(message) {
    const error=new Error(message);error.name='BuildImportError';throw error;
  }
  function checkRows(rows) {
    if (!Array.isArray(rows) || !rows.every(row=>row && typeof row.id==='string' && row.id) ||
        new Set(rows.map(row=>row.id)).size!==rows.length)
      reject('Cannot merge an unreadable or ambiguous saved build library.');
    return rows;
  }
  function activeRecords() {
    const raw=[localStorage.getItem(activeKey),window.sessionStorage?.getItem(activeKey)];
    return raw.filter(value=>value && value!=='null').map(value=>{
      try {return JSON.parse(value);} catch (_) {return {};}
    });
  }
  function conflictsWithActive(active,current,row) {
    if (active?.scope!=='local' || active.id!==row.id) return false;
    if (typeof active.libraryCode==='string') return active.libraryCode!==row.code;
    // First saves can publish the pointer before libraryCode. Match the
    // existing row as bridge.js does, before considering the import's date.
    if (active.libraryCode!==undefined || !validDeviceCode(current?.code,limit) ||
        typeof active.sourceValue!=='string') return false;
    if (/^build:[a-f0-9]{24}$/.test(active.sourceValue)) {
      // A saved baseline is linked to its export by name, not by code.
      return typeof active.name==='string' && !!active.name.trim() && active.name===current.name &&
        (current.code!==row.code || current.name!==row.name);
    }
    if (current.code===row.code || !active.sourceValue.startsWith('code:')) return false;
    // The import runs before the bridge. Use the planner's two FNV-1a seeds.
    function hash(seed) {
      for (let i=0;i<current.code.length;i++) seed=Math.imul(seed^current.code.charCodeAt(i),0x1000193)>>>0;
      return seed.toString(16).padStart(8,'0');
    }
    return active.sourceValue==='code:'+hash(0x811c9dc5)+hash(0x050c5d1f);
  }
  const stamp=row=>Number.isFinite(Number(row?.savedAt))?Number(row.savedAt):0;

  function merge(deviceRecord) {
    const legacy=checkRows(JSON.parse(localStorage.getItem(key) || '[]'));
    const combined=new Map(legacy.map(row=>[row.id,row]));
    const packed=new Map();
    if (deviceRecord!==undefined) {
      for (const original of checkRows(deviceRecord.rows)) {
        const {codeBytes,...metadata}=original;
        const code=deviceBuildCode(codeBytes,limit);
        if (!code) reject('Cannot merge an unreadable saved device build.');
        const row={...metadata,code};
        packed.set(row,original);
        if (!combined.has(row.id) || stamp(row)>=stamp(combined.get(row.id))) combined.set(row.id,row);
      }
    }
    const fresh=checkRows(JSON.parse(incoming[key]));
    const retained=preserveActive?activeRecords():[];
    for (const row of fresh) {
      const current=combined.get(row.id);
      if (retained.some(active=>conflictsWithActive(active,current,row))) continue;
      if (!current || stamp(row)>stamp(current)) combined.set(row.id,row);
    }
    const rows=[...combined.values()], serialized=JSON.stringify(rows);
    if (rows.length>1024 || new TextEncoder().encode(serialized).length>limit)
      reject('Merged saved build library exceeds the overlay limit. Import fewer builds.');
    let selected;
    try {selected=JSON.parse(incoming[activeKey] || 'null');} catch (_) {}
    const source=fresh.find(row=>row.id===selected?.id), winner=combined.get(selected?.id);
    const restore=selected?.scope==='local' && source && winner && source.code===winner.code &&
      source.name===winner.name && stamp(source)===stamp(winner) &&
      validDeviceCode(selected.libraryCode,limit) && source.code===selected.libraryCode &&
      typeof selected.sourceValue==='string' && !!selected.sourceValue &&
      (!validDeviceCode(selected.sourceValue,limit) || selected.sourceValue===selected.libraryCode);
    return {rows,serialized,packed,restore:restore?selected.id:null};
  }

  function inGameNamespace(name) {
    if (name.startsWith('solved_exile_poe2_ptr_')) return false;
    if (name.startsWith('solved_exile_poe2_')) return game==='poe2';
    if (name.startsWith('solved_exile_')) return game==='poe1';
    return true; // Shared planner preferences are filtered by the native importer.
  }

  function finish(plan, device) {
    if (!eligible()) return;
    if (plan && (!device || localStorage.getItem(key)!==null)) localStorage.setItem(key,plan.serialized);
    const id=plan?.restore && ((force && !preserveActive) || !activeRecords().length)?plan.restore:null;
    if (id) localStorage.setItem(activeKey,incoming[activeKey]);
    for (const [name,value] of Object.entries(incoming)) {
      if (name!==key && name!==activeKey && inGameNamespace(name) && (force || localStorage.getItem(name)===null))
        localStorage.setItem(name,value);
    }
    if (id) localStorage.setItem(pending,id);
    else localStorage.removeItem(pending);
    localStorage.setItem(marker,run);
    window.__overexileInitialBuild=id;
  }

  async function mergeDevice(db) {
    if (!eligible()) {db?.close();return;}
    if (!db) {finish(merge(),false);return;}
    try {
      const result=await new Promise((resolve,failTransaction)=>{
        const tx=db.transaction('libraries','readwrite'), store=tx.objectStore('libraries');
        const read=store.get(key);
        let plan;
        read.onsuccess=()=>{
          try {
            if (!eligible()) return;
            const record=read.result;
            plan=merge(record);
            // Keep original packed rows, including site-owned metadata. Tag 1
            // is the planner's UTF-8 representation for a complete build code.
            const rows=plan.rows.map(row=>{
              if (plan.packed.has(row)) return plan.packed.get(row);
              if (typeof row.code!=='string' || !row.code) reject('Cannot merge an unreadable saved device build.');
              const {code,...metadata}=row, bytes=new TextEncoder().encode(code);
              const codeBytes=new Uint8Array(bytes.length+1);
              codeBytes[0]=1;codeBytes.set(bytes,1);
              return {...metadata,codeBytes};
            });
            if (!record || rows.length!==record.rows.length || rows.some((row,i)=>row!==record.rows[i]))
              store.put({...record,rows,updatedAt:Date.now()},key);
          } catch (error) {tx.abort();failTransaction(error);}
        };
        tx.oncomplete=()=>resolve(plan);
        tx.onabort=tx.onerror=()=>failTransaction(tx.error);
      });
      if (!result || !eligible()) return;
      finish(result,true);
      if (window.BroadcastChannel) {
        const channel=new BroadcastChannel('solved_exile_local_builds_v1');
        channel.postMessage({kind:'library',key});channel.close();
      }
    } finally {db.close();}
  }

  try {
    const savedRun=localStorage.getItem(marker);
    if (savedRun && (!force || savedRun===run)) {
      window.__overexileInitialBuild=localStorage.getItem(pending);
      return;
    }
    // Older planners and fresh profiles migrate the staged localStorage rows
    // themselves. A current device library requires a transaction in its store.
    if (incoming[key]!==undefined && window.indexedDB) {
      window.__overexileImportReady=openDeviceLibrary(window.indexedDB).then(mergeDevice).catch(fail);
    } else finish(incoming[key]===undefined?null:merge(),false);
  } catch (error) {fail(error);}
}
