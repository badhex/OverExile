// Device libraries use one record per game. Keep the source browser read-only
// on export, including profiles that still use the older localStorage rows.
function openDeviceLibrary(factory) {
  if (!factory) return Promise.resolve(null);
  return new Promise((resolve,reject)=>{
    const request=factory.open('solved_exile_local_builds_v1');
    let missing=false;
    request.onupgradeneeded=()=>{
      missing=true;
      request.transaction.abort(); // Opening an absent database must not create it.
    };
    request.onerror=()=>missing?resolve(null):reject(request.error);
    request.onblocked=()=>reject(new Error('Device build library is busy.'));
    request.onsuccess=()=>{
      const db=request.result;
      if (db.objectStoreNames.contains('libraries')) resolve(db);
      else {db.close();reject(new Error('Unrecognized device build library.'));}
    };
  });
}

function deviceBuildCode(bytes, limit) {
  if (!(bytes instanceof Uint8Array) || !bytes.length || bytes.byteLength>limit+1) return '';
  const tag=bytes[0], data=bytes.subarray(1);
  if (tag===1) return new TextDecoder('utf-8',{fatal:true}).decode(data);
  if (![0,2,3].includes(tag) || Math.ceil(data.length*4/3)>limit) return '';
  // The binary form retains base64url's original padding in the tag.
  const chunks=[];
  for (let i=0;i<data.length;i+=8192)
    chunks.push(String.fromCharCode(...data.subarray(i,i+8192)));
  return btoa(chunks.join('')).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'')+
    (tag===2?'=':tag===3?'==':'');
}

function validDeviceCode(value,limit) {
  return typeof value==='string' && value.length<=limit &&
    (/^SE[BJ]1:[\x21-\x7e]+$/.test(value) ||
     (value.length>=16 && /^e[AFJN][A-Za-z0-9+/_-]+={0,2}$/.test(value)));
}
