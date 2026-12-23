"use strict";
(() => {
  const get = id => document.getElementById(id);
  const sheet = get("pad"), zone = get("zone"), approve = get("consent");
  const begin = get("begin"), message = get("message"), score = get("score");
  const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
  let session = 0, serial = 0, expected = "", observed = "", down, index = 0;
  let taps = 0, swipes = 0, keys = 0, card = 0;
  const labels = {tap:"点击", swipe:"右滑", left:"向左导航", right:"向右导航"};
  const prefix = "umask 077; ulimit -c 0 && /data/adb/modules/afds/bin/afds-agent ";
  const pattern = /^(?:ui-begin|ui-allow-[a-f0-9]{32}|ui-(?:do|ack)-[a-f0-9]{32}-[0-9]{1,2}-(?:tap|swipe|left|right))$/;
  function invoke(cmd) {
    return new Promise((resolve,reject)=>{
      if (!pattern.test(cmd) || document.hidden || !document.hasFocus()) return reject();
      const k="afds_pad_"+(++serial);
      const tid=setTimeout(()=>{delete window[k];reject();},1800);
      window[k]=(rc,out)=>{
        delete window[k];clearTimeout(tid);
        if(rc===0)resolve(String(out).trim());else reject();
      };
      try { window.ksu.exec(prefix+cmd,"{}",k); }
      catch { clearTimeout(tid);delete window[k];reject(); }
    });
  }
  function cancel(text) {
    if(sheet.hidden)return;
    ++session;expected="";down=null;approve.hidden=true;
    message.textContent=text;
    send("stop");
    get("leave").hidden=false;
  }
  function guard(id) {
    if(id!==session || sheet.hidden || document.hidden || !document.hasFocus()
      || innerWidth<screen.width*.92 || innerHeight<screen.height*.70
      || innerWidth>=innerHeight || (window.visualViewport && Math.abs(window.visualViewport.scale-1)>.02)) throw Error();
  }
  function display(){
    score.textContent="点击 "+taps+"　滑动 "+swipes+"　导航 "+keys;
    get("card").textContent="页面 "+(card+1)+" / 2";
  }
  function effect(kind){
    if(!expected || observed || kind!==expected) return;
    observed=kind;
    if(kind==="tap") taps++;
    else if(kind==="swipe") swipes++;
    else {keys++;card=kind==="right"?1:0;}
    display();
    zone.classList.toggle("hit");
  }
  zone.addEventListener("pointerdown",e=>{
    const origin=expected==="tap"?.50:.35;
    if(e.isTrusted && e.isPrimary && (expected==="tap" || expected==="swipe")
        && Math.abs(e.clientX/innerWidth-origin)<.08)down={x:e.clientX,y:e.clientY,id:e.pointerId};
  });
  zone.addEventListener("pointercancel",()=>{down=null;});
  zone.addEventListener("pointerup",e=>{
    if(!e.isTrusted || !down || e.pointerId!==down.id)return;
    const dx=e.clientX-down.x,dy=e.clientY-down.y;
    down=null;
    if(Math.hypot(dx,dy)<12)effect("tap");
    else if(dx>=innerWidth*.20 && Math.abs(dy)<innerHeight*.08)effect("swipe");
  });
  document.addEventListener("keydown",e=>{
    if(!e.isTrusted || e.repeat || document.activeElement!==zone)return;
    if(e.key==="ArrowRight" || e.key==="ArrowLeft"){
      e.preventDefault();
      effect(e.key==="ArrowRight"?"right":"left");
    }
  },true);
  async function run(id,ticket){
    approve.hidden=true;
    zone.focus({preventScroll:true});
    try {
      let step=await invoke("ui-allow-"+ticket);
      for(index=0;index<60;index++){
        guard(id);
        const kind=index<20?"tap":index<40?"swipe":index%2?"left":"right";
        if(!/^[a-f0-9]{32}-[0-9]{1,2}-(tap|swipe|left|right)$/.test(step)
            || !step.endsWith("-"+index+"-"+kind))throw Error();
        message.textContent=(index+1)+" / 60　"+labels[kind];
        zone.focus({preventScroll:true});
        await delay(180);
        guard(id);
        if(document.activeElement!==zone || innerWidth>=innerHeight)throw Error();
        expected=kind;observed="";down=null;
        if(await invoke("ui-do-"+step)!=="sent")throw Error();
        const limit=performance.now()+1800;
        while(!observed && performance.now()<limit){await delay(30);guard(id);}
        guard(id);
        if(observed!==kind)throw Error();
        expected="";
        let next="busy";
        while(next==="busy" && performance.now()<limit){
          await delay(65);guard(id);
          next=await invoke("ui-ack-"+step);
        }
        if(next==="busy")throw Error();
        step=next;
      }
      guard(id);
      if(step!=="complete")throw Error();
      message.textContent="已完成 · 本次授权已结束";
      get("leave").hidden=false;
    } catch {if(id===session)cancel("核验未通过，已请求停止");}
  }
  begin.onclick=async e=>{
    if(!e.isTrusted || !sheet.hidden)return;
    const id=++session;
    sheet.hidden=false;approve.hidden=true;get("leave").hidden=true;
    message.textContent="检查前台与屏幕方向…";
    taps=swipes=keys=card=0;display();
    try {
      const ready=await invoke("ui-begin");
      guard(id);
      if(!/^ready-[a-f0-9]{32}$/.test(ready))throw Error();
      message.textContent="待本人批准 · 最长 120 秒";
      approve.hidden=false;
      approve.onclick=ev=>{
        if(!ev.isTrusted || id!==session || approve.hidden)return;
        run(id,ready.slice(6));
      };
    } catch {if(id===session)cancel("前台检查失败，已请求停止");}
  };
  get("abort").onclick=()=>cancel("已请求停止");
  get("leave").onclick=()=>{++session;sheet.hidden=true;};
  window.addEventListener("blur",()=>cancel("页面失焦，已请求停止"));
  window.addEventListener("resize",()=>cancel("显示变化，已请求停止"));
  document.addEventListener("visibilitychange",()=>{if(document.hidden)cancel("已离开，已请求停止");});
})();
