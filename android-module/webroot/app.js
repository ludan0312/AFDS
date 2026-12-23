"use strict";
const el = id => document.getElementById(id);
const agent = "umask 077; ulimit -c 0 && /data/adb/modules/afds/bin/afds-agent ";
const commands = Object.freeze({
  visible: agent+"visible", request: agent+"request", approve: agent+"approve",
  stop: agent+"stop", start: "sh /data/adb/modules/afds/service.sh"
});
const names = {idle:"空闲 · 未授权",pending:"等待本人批准",authorized:"演练授权中",stopped:"已停止"};
Object.assign(names,{"ui-pending":"等待操作授权","ui-active":"本地受限测试中"});
let seq=0, pending=false;
const scopes={"ask-png":"单张截图","ask-batch":"连续 30 张截图","ask-video":"60 秒屏幕视频"};
Object.assign(names,{capturing:"正在截图",recording:"正在录屏"});
let ticket="";
function render(state) {
  const match=/^(ask-png|ask-batch|ask-video):([a-f0-9]{32})$/.exec(state);
  ticket=match?match[2]:"";
  el("allow").hidden=!ticket;
  el("allow").textContent=match?"仅批准本次"+scopes[match[1]]:"";
  el("status").textContent=match?"等待批准 · "+scopes[match[1]]:Object.hasOwn(names,state)?names[state]:"状态未知 · 请用模块按钮停止";
  el("request").hidden=state!=="idle";
  el("begin").hidden=state!=="idle";
  el("approve").hidden=state!=="pending";
  el("start").hidden=state!=="stopped";
}
function send(op) {
  const grant=op==="allow" && ticket && !document.hidden;
  if ((!Object.hasOwn(commands,op) && !grant) || (pending && op!=="stop")) return;
  const command=grant?agent+"allow-"+ticket:commands[op];
  if(grant || op==="stop"){ticket="";el("allow").hidden=true;}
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
for(const op of ["start","request","approve","allow","stop"]) el(op).onclick=()=>send(op);
document.addEventListener("visibilitychange",()=>send(document.hidden?"stop":"visible"));
window.addEventListener("pagehide",()=>send("stop"));
setInterval(()=>{if(!document.hidden)send("visible");},1000);
if(!document.hidden)send("visible");
