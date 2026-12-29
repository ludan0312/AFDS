const vm=require("node:vm"), fs=require("node:fs"), assert=require("node:assert/strict");
const elements={}, events={}, calls=[];
const document={hidden:false,getElementById:id=>elements[id]??={},addEventListener:(k,f)=>events[k]=f};
const window={addEventListener:document.addEventListener,ksu:{exec:(s,opts,k)=>calls.push([s,k])}};
const intervals=[];
vm.runInNewContext(fs.readFileSync("android-module/webroot/app.js","utf8"),
  {document,window,setTimeout,clearTimeout,btoa:s=>Buffer.from(s,"ascii").toString("base64"),setInterval:f=>intervals.push(f)});
const netPoll=intervals[1];
function reply(rc,out){
  const [cmd,key]=calls.shift();
  window[key](rc,out+"\n");
}
function status(value){netPoll();reply(0,value);}
const auth="a".repeat(32),session="b".repeat(64);
reply(0,"idle"); // initial local visible heartbeat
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
assert.equal(elements["net-status"].textContent,"NAS 未连接");
assert.equal(elements["net-connect"].hidden,false);
elements["net-connect"].onclick();
const start=calls.shift();
assert.ok(start[0].endsWith("afds-agent net-start"));
window[start[1]](0,"accepted");
reply(0,"net-connecting");
assert.match(elements["net-status"].textContent,/正在连接/);
status("net-reconnecting:2:500:dns_timeout");
assert.match(elements["net-status"].textContent,/DNS 超时/);
status("net-error:hostname");
assert.match(elements["net-status"].textContent,/证书名称/);
assert.equal(elements["net-connect"].hidden,false);
status("net-online:lan");
assert.match(elements["net-status"].textContent,/LAN/);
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
// Real-scope prompts use :r and require a distinct sensitive-content warning.
status("net-pending:"+auth+":r");
assert.match(elements["net-consent"].textContent,/真实采集与控制请求/);
assert.match(elements["net-allow"].textContent,/真实屏幕与控制/);
elements["net-allow"].onclick({isTrusted:true});
elements["net-allow"].onclick({isTrusted:true});
sent=calls.shift();assert.ok(sent[0].endsWith("afds-agent net-allow-"+auth));
assert.equal(elements["net-status"].textContent.includes(":r"),false);
window[sent[1]](0,"accepted");reply(0,"net-approving:"+auth+":r");
assert.match(elements["net-status"].textContent,/真实控制请求/);
status("net-active:"+session+":r");
assert.match(elements["net-status"].textContent,/真实屏幕与控制会话进行中/);
assert.match(elements["net-stop-session"].textContent,/真实控制会话/);
// The blocklist is edited from the page and sent as a validated JSON base64 arg.
elements["blocklist-input"].value="com.example.blocked\ncom.tencent.mobileqq\ncom.example.blocked\n";
elements["blocklist-save"].onclick();
const save=calls.shift();
assert.ok(save[0].includes("afds-agent blocklist-set '"));
assert.deepEqual(JSON.parse(Buffer.from(save[0].split("'")[1],"base64").toString()),["com.example.blocked","com.tencent.mobileqq"]);
window[save[1]](0,'["com.example.blocked","com.tencent.mobileqq"]\n');
assert.match(elements["blocklist-status"].textContent,/已保存 2 个黑名单/);
assert.equal(elements["blocklist-input"].value,"com.example.blocked\ncom.tencent.mobileqq");
elements["blocklist-input"].value="bad name";
elements["blocklist-save"].onclick();
assert.match(elements["blocklist-status"].textContent,/格式错误/);
// Privacy settings are also page-editable and sent as validated JSON base64.
elements["privacy-input"].value="com.example.bank\ncom.example.bank\n";
elements["privacy-text"].checked=false;
elements["privacy-save"].onclick();
let privacySave=calls.shift();
assert.ok(privacySave[0].includes("afds-agent privacy-set '"));
assert.deepEqual(JSON.parse(Buffer.from(privacySave[0].split("'")[1],"base64").toString()),{private_packages:["com.example.bank"],allow_text_input:false});
window[privacySave[1]](0,'{"private_packages":["com.example.bank"],"allow_text_input":false}\n');
assert.match(elements["privacy-status"].textContent,/已保存隐私配置/);
assert.equal(elements["privacy-text"].checked,false);
console.log("Network UI two-step approval/deny/stop mock PASS");

document.getElementById("pair-bundle").value="invalid ' pairing token";
elements["pair-request"].onclick({isTrusted:true});
assert.match(elements["pair-result"].textContent,/格式错误/);
elements["pair-bundle"].value="A".repeat(64);
elements["pair-request"].onclick({isTrusted:false});
assert.equal(calls.length,0);
elements["pair-request"].onclick({isTrusted:true});
const req=calls.shift();
assert.ok(req[0].endsWith("afds-agent cert-request"));
assert.equal(elements["pair-bundle"].value,"");
window[req[1]](0,JSON.stringify({state:"prepared",csr_sha256:"test"}));
assert.match(elements["pair-result"].textContent,/test/);
elements["pair-status"].onclick({isTrusted:true});
reply(0,JSON.stringify({state:"installed",identity:"test",expires:1900000000,pin:"demo"}));
assert.match(elements["pair-result"].textContent,/已安装/);
console.log("Pairing UI PASS");
