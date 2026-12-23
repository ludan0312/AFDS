const vm=require("node:vm"), fs=require("node:fs"), assert=require("node:assert/strict");
const elements={}, events={}, calls=[];
const document={hidden:false,getElementById:id=>elements[id]??={},addEventListener:(k,f)=>events[k]=f};
const window={addEventListener:document.addEventListener,ksu:{exec:(s,opts,k)=>calls.push([s,k])}};
const intervals=[];
vm.runInNewContext(fs.readFileSync("android-module/webroot/app.js","utf8"),
  {document,window,setTimeout,clearTimeout,btoa:s=>Buffer.from(s,"ascii").toString("base64"),setInterval:f=>intervals.push(f)});
const poll=intervals[0],netPoll=intervals[1];
function reply(op,state) {
  const [cmd,key]=calls.shift();
  assert.ok(cmd.endsWith("afds-agent "+op));
  window[key](0,state+"\n");
}
reply("visible","idle");
{
  const [cmd,key]=calls.shift();
  assert.ok(cmd.endsWith("afds-agent blocklist-get"));
  window[key](0,"[]\n");
}
{
  const [cmd,key]=calls.shift();
  assert.ok(cmd.endsWith("afds-agent privacy-get"));
  window[key](0,'{"private_packages":[],"allow_text_input":true}\n');
}
assert.equal(elements.request.hidden,false);
elements.request.onclick(); reply("request","pending");
assert.equal(elements.approve.hidden,false);
elements.approve.onclick(); reply("approve","authorized");
assert.equal(elements.approve.hidden,true);
poll(); elements.stop.onclick();
const stale=calls.shift();
reply("halt","stopped"); window[stale[1]](0,"authorized");
assert.equal(elements.start.hidden,false);
document.hidden=true; events.visibilitychange(); reply("stop","stopped");
poll(); assert.equal(calls.length,0);
document.hidden=false;
poll();reply("visible","ask-video:"+"a".repeat(32));
assert.equal(elements.allow.hidden,false);
assert.match(elements.allow.textContent,/60/);
elements.allow.onclick();reply("allow-"+"a".repeat(32),"recording");
assert.equal(elements.allow.hidden,true);
poll();reply("visible","ask-video:bad;echo");
elements.allow.onclick();assert.equal(calls.length,0);
window.ksu=null; poll();
assert.equal(elements.approve.hidden,true);
assert.match(elements.status.textContent,/未知/);
console.log("WebUI mock PASS");
