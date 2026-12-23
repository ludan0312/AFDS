"use strict";
const el = id => document.getElementById(id);
const agent = "umask 077; ulimit -c 0 && /data/adb/modules/afds/bin/afds-agent ";
const commands = Object.freeze({
  visible: agent+"visible", request: agent+"request", approve: agent+"approve",
  stop: agent+"stop", start: "sh /data/adb/modules/afds/service.sh"
});
const names = {idle:"空闲 · 未授权",pending:"等待本人批准",authorized:"演练授权中",stopped:"已停止"};
let seq=0, pending=false;
function render(state) {
  el("status").textContent=Object.hasOwn(names,state)?names[state]:"状态未知 · 请用模块按钮停止";
  el("request").hidden=state!=="idle";
  el("approve").hidden=state!=="pending";
  el("start").hidden=state!=="stopped";
}
function send(op) {
  if (!Object.hasOwn(commands,op) || (pending && op!=="stop")) return;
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
  try {window.ksu.exec(commands[op],"{}",key);}
  catch {finish("unknown");}
}
for(const op of ["start","request","approve","stop"]) el(op).onclick=()=>send(op);
document.addEventListener("visibilitychange",()=>send(document.hidden?"stop":"visible"));
window.addEventListener("pagehide",()=>send("stop"));
setInterval(()=>{if(!document.hidden)send("visible");},1000);
if(!document.hidden)send("visible");
