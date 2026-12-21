// Keep the comparison inside the planner page. A group is one actual link,
// not the union of all supports for that skill used by the native filter.
const missingGems = (() => {
  const aliases = typeof poe2SupportAliases !== 'undefined' ? poe2SupportAliases :
    (typeof module === 'object' && module.exports ? require('./poe2-support-aliases.json') : []);
  const names = new Map(), ids = new Map();
  const key = name => name.trim().toLowerCase().replace(/’/g,"'").replace(/\s+/g,' ')
    .replace(/ support$/, '').replace(/ ([123])$/, (_, tier) => ' ' + 'i'.repeat(Number(tier)));
  for (const alias of aliases) {
    for (const name of [alias.name,...alias.formerNames]) names.set(key(name),alias.skillId);
    for (const id of alias.formerSkillIds || []) ids.set(id,alias.skillId);
  }
  const text = s => typeof s==='string' && s.length<=160 && !!s.trim();
  const level = n => Number.isInteger(n) && n>0 && n<=100 ? n : null;
  const list = (a,n) => Array.isArray(a) && a.length<=n;

  // The character worker and the native catalogue can give the very same
  // support different item IDs. Their skill IDs agree. Use the raw sockets
  // for membership and levels as the worker can omit links or default to 20.
  function character(skills, workerGroups) {
    if (!list(skills,256) || !skills.length || !list(workerGroups,256)) return null;
    const byName = new Map();
    for (const group of workerGroups) {
      if (group?.source || !list(group?.gems,32)) continue;
      for (const gem of group.gems) {
        if (!text(gem?.skill_id) || !text(gem.name)) continue;
        const label=key(gem.name), id=ids.get(gem.skill_id) || gem.skill_id;
        byName.set(label,byName.has(label) && byName.get(label)!==id ? null : id);
      }
    }
    function read(item,support) {
      const name=text(item?.typeLine) ? item.typeLine : item?.baseType;
      if (!text(name)) return null;
      const label=key(name);
      const id=byName.get(label) || (support && names.get(label)) || '';
      const prop=list(item.properties,64) && item.properties.find(p=>p?.type===5 || p?.name==='Level');
      const value=prop?.values?.[0]?.[0];
      const n=text(value) ? Number(/^(\d+)(?:\s|$)/.exec(value)?.[1]) : value;
      return {id,name,level:level(n)};
    }
    const groups=[];
    let total=0;
    for (const item of skills) {
      const skill=read(item,false), links=item?.socketedItems ?? [];
      if (!skill || !list(links,31) || (total+=1+links.length)>2048) return null;
      const supports=links.map(item=>read(item,true));
      if (supports.includes(null)) return null;
      groups.push({...skill,supports});
    }
    return {groups};
  }

  function guide(view, catalogue, renamed) {
    if (!catalogue || !list(view?.groups,256) || !list(view.gems,2048)) return null;
    const groups=[];
    let partial=false;
    for (const row of view.groups) {
      if (!Array.isArray(row)) return null;
      const [flags,start,count]=row;
      // Bit 0 enables a group. Bit 5 marks granted skills (e.g. Bow Shot
      // and Dodge Roll), which use a different ID space from cuttable gems.
      if (!(flags&1) || (flags&32) || !count) continue;
      if (!Number.isInteger(start) || !Number.isInteger(count) || start<0 || count<1 ||
          count>32 || start+count>view.gems.length) return null;
      let skill, meta;
      const supports=[];
      for (let i=start;i<start+count;i++) {
        const socket=view.gems[i];
        // [catalogue ID, base level, quality, enabled, ... , unresolved selector]
        if ((socket?.[3]!=null && !(socket[3]&1)) || (socket?.[0]===0 && !socket[11])) continue;
        const gem=renamed?.get(i) || catalogue.get(socket?.[0]);
        if (!text(gem?.skillId) || !text(gem.label)) {partial=true;continue;}
        const entry={id:gem.skillId,name:gem.label,level:level(socket[1])};
        if (gem.support) supports.push(entry);
        else if (i===start) {skill=entry;meta=gem.meta;}
        else if (meta) supports.push({...entry,linkedSkill:true});
        else partial=true;
      }
      if (skill) groups.push({...skill,supports});
      else if (supports.length) partial=true;
    }
    return groups.length ? {groups,partial} : null;
  }

  function valid(data) {
    const gem=g=>text(g?.name) && (g.id==='' || text(g.id)) && (g.level==null || level(g.level));
    return list(data?.groups,256) && data.groups.length>0 && data.groups.every(g=>gem(g) &&
      list(g.supports,31) && g.supports.every(gem));
  }
  const same = (a,b) => a.id && b.id ? a.id===b.id : key(a.name)===key(b.name);
  const low = (gem,current) => !!current.level && !!gem.level && current.level<gem.level;

  // Work down from the highest target. Take the lowest sufficient copy or,
  // if none is high enough, save the better copies for the remaining sockets.
  function pairCopies(requests,spares) {
    const pairs=[];
    for (const request of [...requests].sort((a,b)=>b.gem.level-a.gem.level)) {
      const matches=copy=>same(request.gem,copy.gem);
      let i=spares.findIndex(copy=>matches(copy) && !low(request.gem,copy.gem));
      if (i<0) i=spares.findIndex(matches);
      if (i>=0) pairs.push([request,spares.splice(i,1)[0]]);
    }
    return pairs;
  }
  const byLevel=(a,b)=>(a.gem.level ?? Infinity)-(b.gem.level ?? Infinity);

  // Assign duplicate skills together. A greedy match can take the only
  // correctly linked copy away from a later group. The Hungarian algorithm
  // minimizes total cost, with empty columns for missing skills. Keeping one
  // extra socket linked takes precedence over all possible level differences.
  function assignSkills(wanted,available) {
    const n=wanted.length, m=Math.max(n,available.length);
    const priority=1+wanted.reduce((sum,group)=>sum+1+group.links.length,0);
    const costs=wanted.map(({gem:skill,links})=>available.map(group=>{
      if (!same(skill,group.skill)) return 0;
      const pairs=pairCopies(links,[...group.links]);
      const upgrades=pairs.filter(([want,copy])=>low(want.gem,copy.gem)).length;
      return -(1+pairs.length)*priority+upgrades+Number(low(skill,group.skill));
    }));
    const rows=new Int32Array(m+1), previous=new Int32Array(m+1);
    const u=new Int32Array(n+1), v=new Int32Array(m+1);
    for (let i=1;i<=n;i++) {
      rows[0]=i;
      const distance=Array(m+1).fill(Infinity), used=new Set();
      let j=0;
      do {
        used.add(j);
        const row=rows[j];
        let step=Infinity, next=0;
        for (let k=1;k<=m;k++) {
          if (used.has(k)) continue;
          const cost=(costs[row-1][k-1] ?? 0)-u[row]-v[k];
          if (cost<distance[k]) {distance[k]=cost;previous[k]=j;}
          if (distance[k]<step) {step=distance[k];next=k;}
        }
        for (let k=0;k<=m;k++) {
          if (used.has(k)) {u[rows[k]]+=step;v[k]-=step;}
          else distance[k]-=step;
        }
        j=next;
      } while (rows[j]);
      do {rows[j]=rows[previous[j]];j=previous[j];} while (j);
    }
    available.forEach((group,index)=>{
      const row=rows[index+1]-1;
      if (row<0 || !costs[row][index]) return;
      const request=wanted[row];
      request.match=group.skill;
      group.used=true;
      for (const [link,copy] of pairCopies(request.links,group.links)) link.match=copy.gem;
    });
  }

  function compare(plan, owned) {
    if (!valid(plan) || !valid(owned)) return null;
    const result={groups:[],count:0,partial:!!plan.partial};
    const wanted=plan.groups.map(skill=>({gem:skill,links:skill.supports.map(gem=>({gem}))}));
    const available=owned.groups.map(skill=>({skill,links:skill.supports.map(gem=>({gem,from:skill.name})).sort(byLevel)}));
    assignSkills(wanted,available);
    // Spells can move between a standalone slot and a meta skill. Only
    // consider spares once all correct placements have been reserved.
    const pending=wanted.flatMap(group=>[group,...group.links]).filter(req=>!req.match);
    const spares=available.flatMap(group=>group.used ? group.links : [{gem:group.skill},...group.links]);
    for (const [request,copy] of pairCopies(pending,spares.sort(byLevel))) {
      request.match=copy.gem;
      request.action=copy.from ? {kind:'move',name:request.gem.name,from:copy.from} :
        {kind:'link',name:request.gem.name};
    }
    for (const group of wanted) {
      const changes=[];
      function check({gem,match:current,action},kind) {
        if (!current) {changes.push({kind,name:gem.name});return;}
        if (action) changes.push(action);
        if (!gem.level || (!current.level && gem.level>1)) result.partial=true;
        else if (low(gem,current))
          changes.push({kind:'level',name:gem.name,current:current.level,target:gem.level});
      }
      check(group,'skill');
      for (const link of group.links) check(link,link.gem.linkedSkill?'linkedSkill':'support');
      if (changes.length) result.groups.push({skill:group.gem.name,changes});
      result.count+=changes.length;
    }
    return result;
  }

  function panel(doc,i18n,schedule) {
    const {t}=i18n;
    function node(tag,label) {
      const el=doc.createElement(tag);
      if (label) el.textContent=label;
      return el;
    }
    const details=node('details'), summary=node('summary'), body=node('div');
    details.dataset.overexileMissingGems='';
    details.append(summary,body);
    details.addEventListener('toggle',schedule);
    let previous, snapshot;
    return (list,plan,state)=>{
      if (!list) {
        details.remove();
        previous=snapshot=null;
        return false;
      }
      const mount=details.nextElementSibling!==list;
      if (mount) list.before(details);
      const key=JSON.stringify([plan,state.enabled,state.status,i18n.locale,details.open]);
      if (previous===key && snapshot===state.gems) return mount;
      previous=key;
      snapshot=state.gems;
      const result=compare(plan,snapshot);
      const label=!result ? t('Unavailable') : result.count ? t('To do · {count}',result) :
        result.partial ? t('Incomplete data') : t('All gems match');
      summary.replaceChildren(node('strong',t('Missing gems')),node('span',label));
      body.replaceChildren();
      if (!details.open) return true;
      if (state.status) body.append(node('p',state.status));
      if (!result) {
        const message=!state.enabled ? t('Character tracking is off.') :
          !plan ? t('Guide gems unavailable') : t('Refresh your character in Settings → OverExile → Current character.');
        body.append(node('p',message));
        return true;
      }
      if (result.partial) body.append(node('p',t('Some gems or levels could not be checked.')));
      for (const group of result.groups) {
        const block=node('div'), heading=node('div');
        heading.append(node('strong',group.skill));
        block.append(heading);
        for (const change of group.changes) {
          if (change.kind==='skill') {heading.append(node('span',t('Missing skill')));continue;}
          const row=node('div');
          const action=change.kind==='link' ? t('Link skill') : change.kind==='linkedSkill' ? t('Missing skill') :
            change.kind==='support' ? t('Missing support') :
            change.kind==='move' ? t('Move from {from}',change) : t('Level {current} → {target}',change);
          if (change.name===group.skill) heading.append(node('span',action));
          else {row.append(node('span',change.name),node('span',action));block.append(row);}
        }
        body.append(block);
      }
      return true;
    };
  }
  return {character,guide,compare,panel};
})();
if (typeof module === 'object' && module.exports) module.exports=missingGems;
