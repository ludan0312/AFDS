const vm=require("node:vm"), fs=require("node:fs"), assert=require("node:assert/strict");
const elements={}, events={}, calls=[];
const document={hidden:false,getElementById:id=>elements[id]??={},addEventListener:(k,f)=>events[k]=f};
const window={addEventListener:document.addEventListener,ksu:{exec:(s,opts,k)=>calls.push([s,k])}};
const intervals=[];
vm.runInNewContext(fs.readFileSync("android-module/webroot/app.js","utf8"),
  {document,window,setTimeout,clearTimeout,setInterval:f=>intervals.push(f)});
const netPoll=intervals[1];
function reply(rc,out){
  const [cmd,key]=calls.shift();
  window[key](rc,out+"\n");
}
function status(value){netPoll();reply(0,value);}
const auth="a".repeat(32),session="b".repeat(64);
reply(0,"idle"); // initial local visible heartbeat
assert.equal(elements["net-status"].textContent,"NAS 未连接");
assert.equal(elements["net-connect"].hidden,false);
elements["net-connect"].onclick();
const start=calls.shift();
assert.ok(start[0].endsWith("afds-agent net-start"));
window[start[1]](0,"accepted");
reply(0,"net-connecting");
assert.match(elements["net-status"].textContent,/正在连接/);
status("net-online");
assert.match(elements["net-status"].textContent,/已连接/);
assert.equal(elements["net-stop"].hidden,false);
status("net-pending:"+auth);
assert.match(elements["net-status"].textContent,/等待你决定/);
assert.equal(elements["net-allow"].hidden,false);
netPoll();
const stalePoll=calls.shift();
assert.ok(stalePoll[0].endsWith("afds-agent net-status"));
elements["net-allow"].onclick({isTrusted:false});
assert.equal(calls.length,0);
elements["net-allow"].onclick({isTrusted:true});
assert.equal(calls.length,0);
assert.match(elements["net-allow"].textContent,/再次点击确认/);
assert.equal(elements["net-allow"].hidden,false);
elements["net-allow"].onclick({isTrusted:true});
let sent=calls.shift();
assert.ok(sent[0].endsWith("afds-agent net-allow-"+auth));
window[stalePoll[1]](0,"net-online\n"); // stale poll completion must not overwrite the command
assert.match(elements["net-status"].textContent,/等待 NAS 确认/);
assert.equal(elements["net-allow"].hidden,true);
assert.equal(elements["net-deny"].hidden,true);
elements["net-deny"].onclick({isTrusted:true});
assert.equal(calls.length,0); // the in-flight decision hides lock out a second command
window[sent[1]](0,"accepted");
reply(0,"net-approving:"+auth);
assert.match(elements["net-status"].textContent,/等待 NAS 确认/);
assert.equal(elements["net-allow"].hidden,true);
status("net-active:"+session);
assert.match(elements["net-status"].textContent,/只回显测试字节/);
assert.equal(elements["net-stop-session"].hidden,false);
elements["net-stop-session"].onclick();
sent=calls.shift();assert.ok(sent[0].endsWith("afds-agent net-stop-session"));
assert.match(elements["net-status"].textContent,/正在停止/);
window[sent[1]](0,"accepted");reply(0,"net-stopping:"+session);
assert.match(elements["net-status"].textContent,/正在停止/);
status("net-online");
assert.equal(elements["net-stop-session"].hidden,true);
status("net-pending:"+auth);
elements["net-deny"].onclick();
sent=calls.shift();assert.ok(sent[0].endsWith("afds-agent net-deny-"+auth));
window[sent[1]](0,"accepted");reply(0,"net-online");
assert.equal(elements["net-allow"].hidden,true);
status("net-error");
assert.equal(elements["net-connect"].hidden,false);
status("net-pending:bad;echo");
assert.equal(elements["net-allow"].hidden,true);
elements["net-allow"].onclick({isTrusted:true});assert.equal(calls.length,0);
console.log("Network UI two-step approval/deny/stop mock PASS");
