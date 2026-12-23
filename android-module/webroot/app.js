"use strict";
const el = id => document.getElementById(id);
const agent = "umask 077; ulimit -c 0 && /data/adb/modules/afds/bin/afds-agent ";
const commands = Object.freeze({
  visible: agent+"visible", request: agent+"request", approve: agent+"approve",
  stop: agent+"stop", halt: agent+"halt", start: "sh /data/adb/modules/afds/service.sh"
});
const names = {idle:"空闲 · 未授权",pending:"等待本人批准",authorized:"演练授权中",stopped:"已停止"};
Object.assign(names,{"ui-pending":"等待操作授权","ui-active":"本地受限测试中"});
let seq=0, pending=false, agentState="unknown";
const scopes={"ask-png":"单张截图","ask-batch":"连续 30 张截图","ask-video":"60 秒屏幕视频"};
Object.assign(names,{capturing:"正在截图",recording:"正在录屏"});
let ticket="";
function render(state) {
  agentState=state;
  const match=/^(ask-png|ask-batch|ask-video):([a-f0-9]{32})$/.exec(state);
  ticket=match?match[2]:"";
  el("allow").hidden=!ticket;
  el("allow").textContent=match?"仅批准本次"+scopes[match[1]]:"";
  el("status").textContent=match?"等待批准 · "+scopes[match[1]]:Object.hasOwn(names,state)?names[state]:"状态未知 · 请用模块按钮停止";
  el("request").hidden=state!=="idle";
  el("begin").hidden=state!=="idle";
  el("approve").hidden=state!=="pending";
  el("start").hidden=state!=="stopped";
  renderNet();
}
function send(op) {
  const grant=op==="allow" && ticket && !document.hidden;
  if ((!Object.hasOwn(commands,op) && !grant) || (pending && op!=="stop" && op!=="halt")) return;
  const command=grant?agent+"allow-"+ticket:commands[op];
  if(grant || op==="stop" || op==="halt"){ticket="";el("allow").hidden=true;}
  pending=true;
  const n=++seq, key="afds_cb_"+n;
  const finish=state=>{
    delete window[key];
    clearTimeout(timer);
    if(n!==seq) return;
    pending=false;
    render(state);
  };
  const timer=setTimeout(()=>finish("unknown"),1600);
  window[key]=(rc,out)=>finish(rc===0?String(out).trim():"unknown");
  try {window.ksu.exec(command,"{}",key);}
  catch {finish("unknown");}
}
for(const op of ["start","request","approve","allow"]) el(op).onclick=()=>send(op);
el("stop").onclick=()=>send("halt");
let netBusy=false, netSeq=0, netState="net-stopped", netInflight="", allowArmed="", allowArmedAt=0;
const netWords=/^(?:net-(?:start|stop|stop-session|status)|net-(?:allow|deny)-[a-f0-9]{32})$/;
const netNames={
  "net-stopped":"NAS 未连接", "net-connecting":"正在连接 NAS…",
  "net-online":"NAS 已连接 · 在线",
  "net-approving":"已批准，等待 NAS 确认…",
  "net-error":"连接失败或已断开 · 请重试", "unknown":"网络状态未知"
};
function renderNet() {
  const pending=/^net-pending:([a-f0-9]{32})(:r)?$/.exec(netState);
  const approving=/^net-approving:([a-f0-9]{32})(:r)?$/.exec(netState);
  const active=/^net-active:([a-f0-9]{64})(:r)?$/.exec(netState);
  const stopping=/^net-stopping:([a-f0-9]{64})(:r)?$/.exec(netState);
  const reconnecting=/^net-reconnecting:\d+:\d+$/.exec(netState);
  if(!pending||allowArmed!==pending[1])allowArmed="";
  const deciding=/^net-(?:allow-|deny-|stop-session$|stop$)/.test(netInflight);
  const connected=netState.startsWith("net-online")||pending||approving||active||stopping||reconnecting;
  const service=agentState!=="stopped"&&agentState!=="unknown";
  let text=netNames[netState];
  if(pending)text=pending[2]?"真实屏幕与控制请求等待你决定":"有远程合成转发请求等待你决定";
  if(approving)text=approving[2]?"已批准真实控制请求，等待会话就绪…":"已批准，等待 NAS 确认…";
  if(active)text=active[2]?"真实屏幕与控制会话进行中":"合成转发会话进行中 · 只回显测试字节";
  if(stopping)text=stopping[2]?"正在停止真实控制会话…":"正在停止合成会话…";
  if(reconnecting)text="NAS 连接中断 · 按策略重连中…";
  el("net-status").textContent=text??"网络状态未知";
  el("net-connect").hidden=!service||!(netState==="net-stopped"||netState==="net-error"||netState==="unknown");
  el("net-stop").hidden=!connected||deciding;
  el("net-consent").hidden=!pending||document.hidden||deciding;
  el("net-allow").hidden=!pending||document.hidden||deciding;
  el("net-deny").hidden=!pending||document.hidden||deciding;
  el("net-stop-session").hidden=!active||document.hidden||deciding;
  el("net-consent").textContent=pending?(pending[2]
    ?"真实采集与控制请求：批准后本次会话可获取当前屏幕画面，并执行点击、滑动、返回/主页键及配置允许的打开应用。可能包含敏感内容，只有本次本人授权可用。"
    :"已认证客户端请求建立合成转发会话。批准后只在这次会话内原样回显测试字节，最长 45 秒等待你的决定。离开本页或停止服务都会断开。"):"";
  el("net-allow").textContent=allowArmed?"再次点击确认 · 仅批准本次":(pending&&pending[2]?"仅批准本次真实屏幕与控制":"仅批准本次合成转发");
  el("net-stop-session").textContent=active&&active[2]?"停止本次真实控制会话":"停止本次合成会话";
}
function netSend(word) {
  if(!netWords.test(word))return;
  // Background status polling must never swallow an explicit owner command.
  // A real command preempts an in-flight poll; its stale callback is ignored
  // by the sequence check below.
  if(netBusy){
    if(netInflight==="net-status"&&word!=="net-status"){netBusy=false;netInflight="";}
    else return;
  }
  if(word.startsWith("net-allow-")||word.startsWith("net-deny-")){
    const match=/^net-pending:([a-f0-9]{32})(?::r)?$/.exec(netState);
    if(!match||!word.endsWith(match[1])||document.hidden)return;
  }
  if(word==="net-stop-session"&&!/^net-active:[a-f0-9]{64}(?::r)?$/.test(netState))return;
  // Hide decision controls before the async root callback. These are optimistic
  // display states; a rejected/stale command is corrected by the next poll.
  if(word.startsWith("net-allow-")){
    const pending=/^net-pending:[a-f0-9]{32}(:r)?$/.exec(netState);
    netState="net-approving:"+word.slice("net-allow-".length)+(pending?pending[1]||"":"");
  }
  if(word.startsWith("net-deny-"))netState="net-online";
  if(word==="net-stop-session"&&/^net-active:/.test(netState))netState="net-stopping:"+netState.slice("net-active:".length);
  netBusy=true; netInflight=word; renderNet();
  const n=++netSeq,key="afds_net_"+n;
  const finish=(rc,out)=>{
    delete window[key];
    clearTimeout(timer);
    if(n!==netSeq)return;
    netBusy=false; netInflight="";
    if(word==="net-status"){netState=rc===0?String(out).trim():"unknown";renderNet();}
    else netPoll();
  };
  const timer=setTimeout(()=>finish(1,""),1600);
  window[key]=(rc,out)=>finish(rc,out);
  try {window.ksu.exec(agent+word,"{}",key);}
  catch {finish(1,"");}
}
function netPoll(){if(!netBusy&&!document.hidden)netSend("net-status");}
el("net-connect").onclick=()=>netSend("net-start");
el("net-stop").onclick=()=>netSend("net-stop");
el("net-allow").onclick=(event)=>{
  if(!event||event.isTrusted!==true||document.hidden)return;
  const m=/^net-pending:([a-f0-9]{32})(?::r)?$/.exec(netState);if(!m)return;
  if(allowArmed===m[1]&&Date.now()-allowArmedAt<5000){allowArmed="";netSend("net-allow-"+m[1]);return;}
  allowArmed=m[1];allowArmedAt=Date.now();renderNet();
};
el("net-deny").onclick=()=>{const m=/^net-pending:([a-f0-9]{32})(?::r)?$/.exec(netState);if(m)netSend("net-deny-"+m[1]);};
el("net-stop-session").onclick=()=>netSend("net-stop-session");
let blockBusy=false, blockSeq=0;
function blockGet(){
  if(blockBusy||document.hidden)return;
  blockBusy=true;
  const n=++blockSeq,key="afds_block_"+n;
  const finish=(rc,out)=>{
    delete window[key];clearTimeout(timer);
    if(n!==blockSeq)return;
    blockBusy=false;
    if(rc!==0){el("blocklist-status").textContent="读取失败";return;}
    try{
      const list=JSON.parse(String(out).trim()||"[]");
      if(!Array.isArray(list)||list.some(p=>typeof p!=="string"))throw Error();
      el("blocklist-input").value=list.join("\n");
      el("blocklist-status").textContent="已加载 "+list.length+" 个黑名单包名";
    }catch{el("blocklist-status").textContent="黑名单格式错误";}
  };
  const timer=setTimeout(()=>finish(1,""),3000);
  window[key]=(rc,out)=>finish(rc,out);
  try{window.ksu.exec(agent+"blocklist-get","{}",key);}
  catch{finish(1,"");}
}
function blockSave(){
  if(blockBusy){el("blocklist-status").textContent="正在处理，请稍候";return;}
  const values=el("blocklist-input").value.split(/\r?\n/).map(s=>s.trim()).filter(Boolean);
  const list=[...new Set(values)];
  if(list.length>64||list.some(p=>p.length>240||!/^[A-Za-z0-9_][A-Za-z0-9._]*$/.test(p))){
    el("blocklist-status").textContent="包名格式错误或超过 64 个";return;
  }
  let encoded;
  try{encoded=btoa(JSON.stringify(list));}
  catch{el("blocklist-status").textContent="无法编码黑名单";return;}
  blockBusy=true;
  const n=++blockSeq,key="afds_block_"+n;
  const finish=(rc,out)=>{
    delete window[key];clearTimeout(timer);
    if(n!==blockSeq)return;
    blockBusy=false;
    if(rc!==0){el("blocklist-status").textContent="保存失败（配置、权限或格式不符）";return;}
    try{
      const saved=JSON.parse(String(out).trim()||"[]");
      if(!Array.isArray(saved))throw Error();
      el("blocklist-input").value=saved.join("\n");
      el("blocklist-status").textContent="已保存 "+saved.length+" 个黑名单包名 · 对新 launch 立即生效";
    }catch{el("blocklist-status").textContent="已请求保存";}
  };
  const timer=setTimeout(()=>finish(1,""),4000);
  window[key]=(rc,out)=>finish(rc,out);
  try{window.ksu.exec(agent+"blocklist-set '"+encoded+"'","{}",key);}
  catch{finish(1,"");}
}
el("blocklist-refresh").onclick=blockGet;
el("blocklist-save").onclick=blockSave;
let privacyBusy=false, privacySeq=0;
function privacyGet(){
  if(privacyBusy||document.hidden)return;
  privacyBusy=true;
  const n=++privacySeq,key="afds_privacy_"+n;
  const finish=(rc,out)=>{
    delete window[key];clearTimeout(timer);
    if(n!==privacySeq)return;
    privacyBusy=false;
    if(rc!==0){el("privacy-status").textContent="读取失败";return;}
    try{
      const p=JSON.parse(String(out).trim()||"{}");
      if(!p||!Array.isArray(p.private_packages)||typeof p.allow_text_input!=="boolean")throw Error();
      el("privacy-input").value=p.private_packages.join("\n");
      el("privacy-text").checked=p.allow_text_input;
      el("privacy-status").textContent="已加载隐私配置";
    }catch{el("privacy-status").textContent="隐私配置格式错误";}
  };
  const timer=setTimeout(()=>finish(1,""),3000);
  window[key]=(rc,out)=>finish(rc,out);
  try{window.ksu.exec(agent+"privacy-get","{}",key);}
  catch{finish(1,"");}
}
function privacySave(){
  if(privacyBusy){el("privacy-status").textContent="正在处理，请稍候";return;}
  const values=el("privacy-input").value.split(/\r?\n/).map(s=>s.trim()).filter(Boolean);
  const list=[...new Set(values)];
  if(list.length>64||list.some(p=>p.length>240||!/^[A-Za-z0-9_][A-Za-z0-9._]*$/.test(p))){
    el("privacy-status").textContent="包名格式错误或超过 64 个";return;
  }
  const payload={private_packages:list,allow_text_input:!!el("privacy-text").checked};
  let encoded; try{encoded=btoa(JSON.stringify(payload));}catch{el("privacy-status").textContent="无法编码隐私配置";return;}
  privacyBusy=true;
  const n=++privacySeq,key="afds_privacy_"+n;
  const finish=(rc,out)=>{
    delete window[key];clearTimeout(timer);
    if(n!==privacySeq)return;
    privacyBusy=false;
    if(rc!==0){el("privacy-status").textContent="保存失败（配置、权限或格式不符）";return;}
    try{
      const p=JSON.parse(String(out).trim()||"{}");
      if(!p||!Array.isArray(p.private_packages)||typeof p.allow_text_input!=="boolean")throw Error();
      el("privacy-input").value=p.private_packages.join("\n"); el("privacy-text").checked=p.allow_text_input;
      el("privacy-status").textContent="已保存隐私配置 · 对下一次截图/帧/文本立即生效";
    }catch{el("privacy-status").textContent="已请求保存";}
  };
  const timer=setTimeout(()=>finish(1,""),4000);
  window[key]=(rc,out)=>finish(rc,out);
  try{window.ksu.exec(agent+"privacy-set '"+encoded+"'","{}",key);}
  catch{finish(1,"");}
}
el("privacy-refresh").onclick=privacyGet;
el("privacy-save").onclick=privacySave;
document.addEventListener("visibilitychange",()=>send(document.hidden?"stop":"visible"));
window.addEventListener("pagehide",()=>send("stop"));
setInterval(()=>{if(!document.hidden)send("visible");},1000);
setInterval(netPoll,1000);
if(!document.hidden)send("visible");
if(!document.hidden)blockGet();
if(!document.hidden)privacyGet();
