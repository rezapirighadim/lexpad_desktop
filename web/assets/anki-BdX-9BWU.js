import{r as e}from"./read-CHfd-9Na.js";import{i as t,n,r,t as i}from"./ExportSheet-FiofqF5b.js";function a(e){let t=new TextEncoder().encode(e),n=t.length,r=new Uint32Array(((n+8>>6)+1)*16);for(let e=0;e<n;e+=1)r[e>>2]=(r[e>>2]??0)|(t[e]??0)<<24-e%4*8;r[n>>2]=(r[n>>2]??0)|128<<24-n%4*8,r[r.length-1]=n*8;let i=1732584193,a=4023233417,o=2562383102,s=271733878,c=3285377520,l=new Uint32Array(80);for(let e=0;e<r.length;e+=16){for(let t=0;t<16;t+=1)l[t]=r[e+t]??0;for(let e=16;e<80;e+=1){let t=(l[e-3]??0)^(l[e-8]??0)^(l[e-14]??0)^(l[e-16]??0);l[e]=t<<1|t>>>31}let t=i,n=a,u=o,d=s,f=c;for(let e=0;e<80;e+=1){let r,i;e<20?(r=n&u|~n&d,i=1518500249):e<40?(r=n^u^d,i=1859775393):e<60?(r=n&u|n&d|u&d,i=2400959708):(r=n^u^d,i=3395469782);let a=(t<<5|t>>>27)+r+f+i+(l[e]??0)>>>0;f=d,d=u,u=(n<<30|n>>>2)>>>0,n=t,t=a}i=i+t>>>0,a=a+n>>>0,o=o+u>>>0,s=s+d>>>0,c=c+f>>>0}let u=new Uint8Array(20),d=new DataView(u.buffer);return[i,a,o,s,c].forEach((e,t)=>{d.setUint32(t*4,e)}),u}function o(e){return Array.from(a(e),e=>e.toString(16).padStart(2,`0`)).join(``)}var s=4096,c=s,l=3045e3,u=13,d=5,f=10,p=2,m=4061,h=1002,g=489,_=new TextEncoder;function v(e){if(!Number.isSafeInteger(e)||e<0)throw RangeError(`varint ${e}`);if(e<=127)return Uint8Array.of(e);let t=[],n=e;for(;n>0;)t.unshift(n%128),n=Math.floor(n/128);return Uint8Array.from(t.map((e,n)=>n<t.length-1?e|128:e))}function y(e){let t=1,n=Math.floor(e/128);for(;n>0;)t+=1,n=Math.floor(n/128);return t}function ee(e){if(e===null)return{type:0,bytes:new Uint8Array};if(typeof e==`string`){let t=_.encode(e);return{type:t.length*2+13,bytes:t}}if(!Number.isSafeInteger(e))throw RangeError(`not an integer: ${e}`);if(e===0)return{type:8,bytes:new Uint8Array};if(e===1)return{type:9,bytes:new Uint8Array};for(let[t,n]of[[1,1],[2,2],[3,3],[4,4],[5,6],[6,8]]){let r=2**(n*8-1);if(e>=-r&&e<r)return{type:t,bytes:b(e,n)}}throw RangeError(`integer out of range: ${e}`)}function b(e,t){let n=new Uint8Array(t),r=BigInt(e);r<0n&&(r+=1n<<BigInt(t*8));for(let e=t-1;e>=0;--e)n[e]=Number(r&255n),r>>=8n;return n}function x(e){let t=e.map(ee),n=t.map(e=>v(e.type)),r=n.reduce((e,t)=>e+t.length,0),i=r+1;for(;y(i)+r!==i;)i=y(i)+r;let a=t.reduce((e,t)=>e+t.bytes.length,0),o=new Uint8Array(i+a),s=0,c=e=>{o.set(e,s),s+=e.length};return c(v(i)),n.forEach(c),t.forEach(e=>{c(e.bytes)}),o}var S=class{written=new Map;next=2;allocate(){let e=this.next;return this.next+=1,e}set(e,t){this.written.set(e,t)}get count(){return this.next-1}file(){let e=new Uint8Array(this.count*s);for(let[t,n]of this.written)e.set(n,(t-1)*s);return e}};function C(e,t){if(e<=t)return e;let n=g+(e-g)%4092;return n<=t?n:g}function w(e,t,n){let r=C(t,n);return e+r+(r<t?4:0)}function T(e,t,n,r){let i=C(n.length,r),a=i<n.length,o=new Uint8Array(t.length+i+(a?4:0));if(o.set(t,0),o.set(n.subarray(0,i),t.length),a){let t=4092,r=[];for(let a=i;a<n.length;a+=t)r.push(e.allocate());new DataView(o.buffer).setUint32(o.length-4,r[0]??0),r.forEach((a,o)=>{let c=new Uint8Array(s),l=i+o*t;new DataView(c.buffer).setUint32(0,r[o+1]??0),c.set(n.subarray(l,Math.min(l+t,n.length)),4),e.set(a,c)})}return o}function E(e){let t=new Uint8Array(4);return new DataView(t.buffer).setUint32(0,e),t}function D(...e){let t=new Uint8Array(e.reduce((e,t)=>e+t.length,0)),n=0;for(let r of e)t.set(r,n),n+=r.length;return t}function O(e,t,n,r=0){let i=new Uint8Array(s),a=new DataView(i.buffer),o=e===d||e===p,c=o?12:8,l=s,u=[];for(let e of t)l-=e.length,i.set(e,l),u.push(l);if(r+c+u.length*2>l)throw Error(`page overfull`);return a.setUint8(r,e),a.setUint16(r+1,0),a.setUint16(r+3,t.length),a.setUint16(r+5,l===65536?0:l),a.setUint8(r+7,0),o&&a.setUint32(r+8,n??0),u.forEach((e,t)=>{a.setUint16(r+c+t*2,e)}),i}function k(e,t,n){return t+n*2+e<=c}function te(e,t){let n=t.map(e=>({rowid:e.rowid,payload:x(e.values)})),r=[],i=[],a=0,o=()=>{let t=e.allocate(),n=i.map(t=>T(e,D(v(t.payload.length),v(t.rowid)),t.payload,m));e.set(t,O(u,n,void 0)),r.push({page:t,maxKey:i[i.length-1]?.rowid??0}),i=[],a=0};for(let e of n){let t=w(y(e.payload.length)+y(e.rowid),e.payload.length,m);i.length>0&&!k(a+t,8,i.length+1)&&o(),i.push(e),a+=t}(i.length>0||r.length===0)&&o();let s=r;for(;s.length>1;)s=A(e,s);return s[0]?.page??0}function A(e,t){let n=[],r=[],i=0;for(let e of t){let t=r[r.length-1],a=t===void 0?0:4+y(t.maxKey);t!==void 0&&!k(i+a,12,r.length)?(n.push(r),r=[],i=0):i+=a,r.push(e)}return n.push(r),j(n),n.map(t=>{let n=e.allocate(),r=t.slice(0,-1).map(e=>D(E(e.page),v(e.maxKey))),i=t[t.length-1];return e.set(n,O(d,r,i?.page)),{page:n,maxKey:i?.maxKey??0}})}function j(e){let t=e[e.length-1],n=e[e.length-2];if(t!==void 0&&n!==void 0&&t.length===1&&n.length>2){let e=n.pop();e!==void 0&&t.unshift(e)}}function M(e,t){let n=[],r=[],i=[],a=0,o=e=>w(y(e.length),e.length,h);for(let e=0;e<t.length;e+=1){let s=t[e];if(s===void 0)continue;let c=o(s);if(i.length>0&&!k(a+c,8,i.length+1)){if(e===t.length-1){let e=i.pop();e!==void 0&&r.push(e),n.push(i),i=[s],a=c;continue}n.push(i),r.push(s),i=[],a=0;continue}i.push(s),a+=c}n.push(i);let s=n.map(t=>{let n=e.allocate(),r=t.map(t=>T(e,v(t.length),t,h));return e.set(n,O(f,r,void 0)),n}),c=r;for(;s.length>1;){let t=N(e,s,c);s=t.children,c=t.dividers}return s[0]??0}function N(e,t,n){let r=[],i=[],a=t[0];if(a===void 0)return{children:[],dividers:[]};let o={cells:[],right:a},s=0,c=e=>w(4+y(e.length),e.length,h);n.forEach((e,n)=>{let a=t[n+1];if(a===void 0)return;let l=c(e);if(o.cells.length>0&&!k(s+l,12,o.cells.length+1)){r.push(o),i.push(e),o={cells:[],right:a},s=0;return}o.cells.push({child:o.right,entry:e}),o.right=a,s+=l}),r.push(o);let l=r[r.length-1],u=r[r.length-2];if(l!==void 0&&u!==void 0&&l.cells.length===0){let e=u.cells.pop(),t=i.pop();e!==void 0&&t!==void 0&&(l.cells.unshift({child:u.right,entry:t}),i.push(e.entry),u.right=e.child)}return{children:r.map(t=>{let n=e.allocate(),r=t.cells.map(t=>T(e,D(E(t.child),v(t.entry.length)),t.entry,h));return e.set(n,O(p,r,t.right)),n}),dividers:i}}function ne(e,t){let n=e=>e===null?0:typeof e==`number`?1:2;if(n(e)!==n(t))return n(e)-n(t);if(typeof e==`number`&&typeof t==`number`)return e-t;if(typeof e==`string`&&typeof t==`string`){let n=_.encode(e),r=_.encode(t);for(let e=0;e<Math.min(n.length,r.length);e+=1){let t=(n[e]??0)-(r[e]??0);if(t!==0)return t}return n.length-r.length}return 0}function re(e,t){let n=e.rows.map(e=>[...t.map(t=>e.values[t]??null),e.rowid]);return n.sort((e,t)=>{for(let n=0;n<e.length;n+=1){let r=ne(e[n]??null,t[n]??null);if(r!==0)return r}return 0}),n.map(e=>x(e))}function ie(e,t){let n=new DataView(e.buffer);e.set(_.encode(`SQLite format 3\0`),0),n.setUint16(16,s),n.setUint8(18,1),n.setUint8(19,1),n.setUint8(20,0),n.setUint8(21,64),n.setUint8(22,32),n.setUint8(23,32),n.setUint32(24,1),n.setUint32(28,t),n.setUint32(32,0),n.setUint32(36,0),n.setUint32(40,1),n.setUint32(44,4),n.setUint32(48,0),n.setUint32(52,0),n.setUint32(56,1),n.setUint32(60,0),n.setUint32(64,0),n.setUint32(68,0),n.setUint32(92,1),n.setUint32(96,l)}function ae(e,t=[]){let n=new S,r=[];for(let t of e){let e=te(n,t.rows);r.push([`table`,t.name,t.name,e,t.sql])}for(let i of t){let t=e.find(e=>e.name===i.table);if(t===void 0)throw Error(`no table ${i.table}`);let a=M(n,re(t,i.columns));r.push([`index`,i.name,i.table,a,i.sql])}let i=O(u,r.map((e,t)=>{let r=x(e);return T(n,D(v(r.length),v(t+1)),r,m)}),void 0,100);return ie(i,n.count),n.set(1,i),n.file()}var P=17650656e5,oe=`Lexpad`,F=[`Word`,`Meaning`,`Pronunciation`,`PartOfSpeech`,`Examples`,`Notes`,`Topic`,`Level`,`Partners`],I=[`Word → Meaning`,`Meaning → Word`],L=`Lexpad`,R=1,z=``,B={col:`CREATE TABLE col (
  id integer PRIMARY KEY,
  crt integer NOT NULL,
  mod integer NOT NULL,
  scm integer NOT NULL,
  ver integer NOT NULL,
  dty integer NOT NULL,
  usn integer NOT NULL,
  ls integer NOT NULL,
  conf text NOT NULL,
  models text NOT NULL,
  decks text NOT NULL,
  dconf text NOT NULL,
  tags text NOT NULL
)`,notes:`CREATE TABLE notes (
  id integer PRIMARY KEY,
  guid text NOT NULL,
  mid integer NOT NULL,
  mod integer NOT NULL,
  usn integer NOT NULL,
  tags text NOT NULL,
  flds text NOT NULL,
  -- The use of type integer for sfld is deliberate, because it means that integer values in this
  -- field will sort numerically.
  sfld integer NOT NULL,
  csum integer NOT NULL,
  flags integer NOT NULL,
  data text NOT NULL
)`,cards:`CREATE TABLE cards (
  id integer PRIMARY KEY,
  nid integer NOT NULL,
  did integer NOT NULL,
  ord integer NOT NULL,
  mod integer NOT NULL,
  usn integer NOT NULL,
  type integer NOT NULL,
  queue integer NOT NULL,
  due integer NOT NULL,
  ivl integer NOT NULL,
  factor integer NOT NULL,
  reps integer NOT NULL,
  lapses integer NOT NULL,
  left integer NOT NULL,
  odue integer NOT NULL,
  odid integer NOT NULL,
  flags integer NOT NULL,
  data text NOT NULL
)`,revlog:`CREATE TABLE revlog (
  id integer PRIMARY KEY,
  cid integer NOT NULL,
  usn integer NOT NULL,
  ease integer NOT NULL,
  ivl integer NOT NULL,
  lastIvl integer NOT NULL,
  factor integer NOT NULL,
  time integer NOT NULL,
  type integer NOT NULL
)`,graves:`CREATE TABLE graves (
  usn integer NOT NULL,
  oid integer NOT NULL,
  type integer NOT NULL
)`},V=[{name:`ix_notes_usn`,table:`notes`,columns:[4],sql:`CREATE INDEX ix_notes_usn ON notes (usn)`},{name:`ix_cards_usn`,table:`cards`,columns:[5],sql:`CREATE INDEX ix_cards_usn ON cards (usn)`},{name:`ix_revlog_usn`,table:`revlog`,columns:[2],sql:`CREATE INDEX ix_revlog_usn ON revlog (usn)`},{name:`ix_cards_nid`,table:`cards`,columns:[1],sql:`CREATE INDEX ix_cards_nid ON cards (nid)`},{name:`ix_cards_sched`,table:`cards`,columns:[2,7,8],sql:`CREATE INDEX ix_cards_sched ON cards (did, queue, due)`},{name:`ix_revlog_cid`,table:`revlog`,columns:[1],sql:`CREATE INDEX ix_revlog_cid ON revlog (cid)`},{name:`ix_notes_csum`,table:`notes`,columns:[8],sql:`CREATE INDEX ix_notes_csum ON notes (csum)`}];function H(e){return e.replace(/&/g,`&amp;`).replace(/</g,`&lt;`).replace(/>/g,`&gt;`).replace(/"/g,`&quot;`)}function U(e){return H(e.trim()).replace(/\r?\n/g,`<br>`)}function W(e){let t=n(e);return t.length<=1?U(t[0]??``):t.map((e,t)=>`${t+1}. ${U(e)}`).join(`<br>`)}function G(e){return i(e).map(e=>{let t=`<div class="ex" dir="auto">${U(e.sentence)}</div>`,n=e.translation?.trim();return n===void 0||n===``?t:`${t}<div class="tr" dir="auto">${U(n)}</div>`}).join(``)}function K(e,n){let i=(e,t)=>n.has(e)?t():``;return[U(e.headword),W(e),i(`pron`,()=>U(e.pronunciation??``)),i(`pos`,()=>U(e.pos??``)),i(`examples`,()=>G(e)),i(`notes`,()=>U(e.progress?.memo??``)),i(`topic`,()=>U(t(e)??``)),i(`level`,()=>U(e.level??``)),i(`partners`,()=>r(e).map(U).join(`<br>`))]}function se(e){return e.trim().replace(/\s+/g,`_`)}function ce(e){let n=[t(e),e.level].filter(e=>e!==void 0&&e.trim()!==``);return n.length===0?``:` ${n.map(se).join(` `)} `}function le(e){return Number.parseInt(o(e).slice(0,8),16)}function ue(e){return/^-?\d{1,15}$/.test(e)?Number(e):e}var de="abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&()*+,-./:;<=>?@[]^_`{|}~";function fe(e){let t=0n;for(let n of a(`lexpad:${e}`).subarray(0,8))t=t<<8n|BigInt(n);let n=``;do n=(de[Number(t%91n)]??`a`)+n,t/=91n;while(t>0n);return n}function q(e){let t=a(`lexpad-deck:${e}`),n=new DataView(t.buffer);return 2**40+n.getUint32(0)%2**20*2**32+n.getUint32(4)}function J(e,t){let n=Math.max(1,Math.floor(t));for(;e.has(n);)n+=1;return e.add(n),n}var pe=`.card {
  font-family: -apple-system, "Segoe UI", Roboto, "Noto Sans", sans-serif;
  font-size: 22px;
  line-height: 1.5;
  text-align: center;
  color: black;
  background-color: white;
}
.word { font-size: 34px; font-weight: 600; }
.pron { font-size: 18px; opacity: 0.7; }
.pos { font-size: 16px; font-style: italic; opacity: 0.7; }
.meaning { margin-top: 8px; }
.examples { margin-top: 16px; font-size: 18px; }
.ex { margin-top: 8px; }
.tr { opacity: 0.7; }
.notes, .info, .partners { margin-top: 12px; font-size: 16px; opacity: 0.8; }
`,Y=`<div class="word" dir="auto">{{Word}}</div>
{{#Pronunciation}}<div class="pron" dir="auto">{{Pronunciation}}</div>{{/Pronunciation}}`,X=`<div class="meaning" dir="auto">{{Meaning}}</div>
{{#PartOfSpeech}}<div class="pos" dir="auto">{{PartOfSpeech}}</div>{{/PartOfSpeech}}`,Z=`{{#Examples}}<div class="examples">{{Examples}}</div>{{/Examples}}
{{#Notes}}<div class="notes" dir="auto">{{Notes}}</div>{{/Notes}}
{{#Topic}}<div class="info" dir="auto">{{Topic}}{{#Level}} · {{Level}}{{/Level}}</div>{{/Topic}}
{{^Topic}}{{#Level}}<div class="info">{{Level}}</div>{{/Level}}{{/Topic}}
{{#Partners}}<div class="partners" dir="auto">{{Partners}}</div>{{/Partners}}`;function Q(e,t,n,r){return{name:e,ord:t,qfmt:n,afmt:r,bqfmt:``,bafmt:``,did:null,bfont:``,bsize:0}}function me(e,t){return{id:P,name:oe,type:0,mod:t,usn:-1,sortf:0,did:e,tmpls:[Q(I[0],0,Y,`{{FrontSide}}\n\n<hr id=answer>\n\n${X}\n${Z}`),Q(I[1],1,X,`{{FrontSide}}\n\n<hr id=answer>\n\n${Y}\n${Z}`)],flds:F.map((e,t)=>({name:e,ord:t,sticky:!1,rtl:!1,font:`Arial`,size:20,description:``,plainText:!1,collapsed:!1,excludeFromSearch:!1})),css:pe,latexPre:`\\documentclass[12pt]{article}
\\special{papersize=3in,5in}
\\usepackage[utf8]{inputenc}
\\usepackage{amssymb,amsmath}
\\pagestyle{empty}
\\setlength{\\parindent}{0in}
\\begin{document}
`,latexPost:`\\end{document}`,latexsvg:!1,req:[[0,`any`,[0]],[1,`any`,[1]]],tags:[],vers:[]}}function $(e,t,n){return{id:e,mod:n,name:t,usn:e===R?0:-1,lrnToday:[0,0],revToday:[0,0],newToday:[0,0],timeToday:[0,0],collapsed:!1,browserCollapsed:!1,desc:``,dyn:0,conf:1,extendNew:0,extendRev:0}}var he={1:{id:1,mod:0,name:`Default`,usn:0,maxTaken:60,autoplay:!0,timer:0,replayq:!0,new:{bury:!1,delays:[1,10],initialFactor:2500,ints:[1,4,0],order:1,perDay:20},rev:{bury:!1,ease4:1.3,ivlFct:1,maxIvl:36500,perDay:200,hardFactor:1.2},lapse:{delays:[10],leechAction:1,leechFails:8,minInt:1,mult:0},dyn:!1}};function ge(e,n){let r=(n.now??new Date).getTime(),i=Math.floor(r/1e3),a=n.notebookTitle.trim()===``?L:n.notebookTitle.trim(),o=q(a),s={[R]:$(R,`Default`,0),[o]:$(o,a,i)},c=e=>{let r=n.perTopic?t(e):void 0;if(r===void 0)return o;let c=`${a}::${r.replace(/::/g,`:`)}`,l=q(c);return l in s||(s[l]=$(l,c,i)),l},l=new Set,u=new Set,d=[],f=[];e.forEach((e,t)=>{let a=Date.parse(e.createdAt),o=J(l,Number.isNaN(a)?r:a),s=K(e,n.fields),p=e.headword.trim();d.push({rowid:o,values:[null,fe(e.id),P,i,-1,ce(e),s.join(z),ue(p),le(p),0,``]});let m=c(e),h=s[1]===``?[0]:[0,1];for(let e of h){let n=J(u,o+e);f.push({rowid:n,values:[null,o,m,e,i,-1,0,0,t+1,0,0,0,0,0,0,0,0,``]})}});let p=(e,t)=>e.rowid-t.rowid;d.sort(p),f.sort(p);let m={activeDecks:[o],curDeck:o,newSpread:0,collapseTime:1200,timeLim:0,estTimes:!0,dueCounts:!0,curModel:P,nextPos:e.length+1,sortType:`noteFld`,sortBackwards:!1,addToCur:!0,schedVer:2},h=[null,Math.floor(i/86400)*86400,r,r,11,0,0,0,JSON.stringify(m),JSON.stringify({[P]:me(o,i)}),JSON.stringify(s),JSON.stringify(he),`{}`];return ae([{name:`col`,sql:B.col,rows:[{rowid:1,values:h}]},{name:`notes`,sql:B.notes,rows:d},{name:`cards`,sql:B.cards,rows:f},{name:`revlog`,sql:B.revlog,rows:[]},{name:`graves`,sql:B.graves,rows:[]}],V)}async function _e(t,n){let r=ge(t,n);return e([{name:`collection.anki2`,data:r},{name:`media`,data:new TextEncoder().encode(`{}`)}],n.now)}export{_e as buildApkg};