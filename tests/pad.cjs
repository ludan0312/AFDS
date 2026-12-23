const vm=require("node:vm"), fs=require("node:fs"), assert=require("node:assert/strict");
const script=fs.readFileSync("android-module/webroot/pad.js","utf8");
async function test(mode) {
  const elements={}, listeners={}, calls=[];
  const get=id=>elements[id]??={hidden:true,focus(){document.activeElement=this;},
    classList:{toggle(){}},addEventListener:(k,f)=>listeners[k]=f};
  const document={hidden:false,hasFocus:()=>true,getElementById:get,addEventListener:(k,f)=>listeners[k]=f};
  const token="a".repeat(32);
  let index=0,stopped=false,finished;
  const done=new Promise(resolve=>finished=resolve);
  const kind=()=>index<20?"tap":index<40?"swipe":index%2?"left":"right";
  const next=()=>token+"-"+index+"-"+kind();
  const window={addEventListener:document.addEventListener,ksu:{exec:(s,opts,k)=>{
    const cmd=s.split(" ").at(-1);
    calls.push(cmd);
    let reply;
    if(cmd==="ui-begin")reply="ready-"+token;
    else if(cmd==="ui-allow-"+token)reply=next();
    else if(cmd==="ui-do-"+next()){
      if(mode==="stop")get("abort").onclick();
      const e={isTrusted:mode!=="untrusted",isPrimary:true,pointerId:1,clientY:350,preventDefault(){}};
      if(index<40){
        listeners.pointerdown({...e,clientX:index<20?200:140});
        listeners.pointerup({...e,clientX:index<20?200:260});
      }else listeners.keydown({...e,key:index%2?"ArrowLeft":"ArrowRight"});
      reply="sent";
    }else if(cmd==="ui-ack-"+next()){
      reply=++index===60?"complete":next();
      if(index===60)setImmediate(finished);
    }else throw Error("unexpected");
    window[k](0,reply);
  }}};
  let t=0;
  vm.runInNewContext(script,{window,document,innerWidth:400,innerHeight:800,screen:{width:400,height:850},
    performance:{now:()=>t+=60},setTimeout:(f,ms)=>ms===1800?null:setImmediate(f),clearTimeout:()=>{},
    send:op=>{assert.equal(op,"stop");stopped=true;setImmediate(finished);}});
  await get("begin").onclick({isTrusted:false});
  assert.equal(calls.length,0);
  await get("begin").onclick({isTrusted:true});
  assert.equal(get("message").textContent,"待本人批准 · 最长 45 秒");
  get("consent").onclick({isTrusted:false});
  assert.equal(calls.length,1);
  get("consent").onclick({isTrusted:true});
  await done;
  assert.equal(stopped,mode!=="ok");
  assert.equal(index,mode==="ok"?60:0);
  if(mode==="ok")assert.equal(get("score").textContent,"点击 20　滑动 20　导航 20");
}
const watchdog=setTimeout(()=>process.exit(1),4000);
(async()=>{for(const mode of ["ok","untrusted","stop"])await test(mode);
  clearTimeout(watchdog);console.log("pad events and cancellation PASS");})();
