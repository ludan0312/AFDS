"""Docker Desktop acceptance from WSL2. Local-only; all fixture resources are disposable."""
import contextlib
import io
import json
import os
from pathlib import Path
import secrets
import socket
import socketserver
import subprocess as sp
import sys
import tarfile
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
from enrollment_loopback import run

IMAGE = "afds-nas:1.1.3-dev"
CLI = ["docker.exe", "--context", "desktop-linux"]
REG = "/var/lib/afds-registry"
PKI = "/etc/afds-pki"
COMMON = ["--read-only", "--cap-drop", "ALL", "--security-opt", "no-new-privileges:true",
          "--pids-limit", "64", "--memory", "128m", "--pull", "never"]


def docker(*args, data=None):
    proc = sp.run([*CLI,*args],input=data,capture_output=True,timeout=60)
    if proc.returncode:
        raise RuntimeError(f"Docker {args[0]} failed: {proc.stderr.decode(errors='replace')[:300]}")
    return proc.stdout.strip()


# WSL NAT may have a separate loopback. Only carry TLS ciphertext to Windows
# loopback via stdio, without publishing either service to a LAN address.
BRIDGE = """
import socket,sys,threading,os
s=socket.create_connection(('127.0.0.1',int(sys.argv[1])),5)
s.settimeout(None)
def push():
    try:
        while data:=os.read(0,65536):
            s.sendall(data)
        s.shutdown(socket.SHUT_WR)
    except OSError:
        pass
threading.Thread(target=push,daemon=True).start()
while data:=s.recv(65536):
    sys.stdout.buffer.write(data)
    sys.stdout.buffer.flush()
"""


def forward(stack, local, published):
    class Handler(socketserver.BaseRequestHandler):
        def handle(self):
            with sp.Popen(["python.exe","-I","-u","-c",BRIDGE,str(published)], stdin=sp.PIPE,
                          stdout=sp.PIPE, stderr=sp.DEVNULL,bufsize=0) as proc:
                def push():
                    try:
                        while packet:=self.request.recv(65536):
                            proc.stdin.write(packet)
                    except (OSError,ValueError):
                        pass
                    finally:
                        proc.stdin.close()
                threading.Thread(target=push,daemon=True).start()
                try:
                    while packet:=proc.stdout.read(65536):
                        self.request.sendall(packet)
                except OSError:
                    pass
                finally:
                    if proc.poll() is None:
                        proc.terminate()
    class Server(socketserver.ThreadingTCPServer):
        daemon_threads=True
    proxy=stack.enter_context(Server(("127.0.0.1",local),Handler))
    threading.Thread(target=proxy.serve_forever,daemon=True).start()
    stack.callback(proxy.shutdown)


class Deployment:
    def __init__(self, stack):
        self.stack = stack
        self.prefix = "afds-lab-"+secrets.token_hex(6)
        self.issuer = self.prefix+"-issuer"
        self.nas = self.prefix+"-nas"
        endpoint = docker("context","inspect","desktop-linux","--format","{{.Endpoints.docker.Host}}")
        if endpoint != b"npipe:////./pipe/dockerDesktopLinuxEngine":
            raise RuntimeError("expected local Docker Desktop")
        self.image = docker("image","inspect",IMAGE,"--format","{{.Id}}").decode()
        print(self.prefix, self.image, flush=True)

    def deploy(self,root,nas,ca):
        volumes = {k:self.prefix+"-"+k for k in ("enroll","relay","registry")}
        for name in volumes.values():
            if sp.run([*CLI,"volume","inspect",name], capture_output=True).returncode==0:
                raise RuntimeError("volume collision")
            docker("volume","create","--label","afds.test="+self.prefix,name)
            self.stack.callback(docker,"volume","rm",name)
        # Only the test-generated allowlist of files enters the two service volumes.
        issuer = json.loads((root/"issuer.json").read_bytes())
        issuer["listen"]="0.0.0.0:49158"
        config=dict(schema_version=1,listen="0.0.0.0:49157",server_certificate="/etc/afds/server.pem",
                    server_private_key="/etc/afds/server.key",client_trust_anchors="/etc/afds/client-ca.pem",
                    identity_policy="/etc/afds/policy.json",log_directory="/var/log/afds")
        files={"relay/config.json":json.dumps(config).encode(),"enroll/issuer.json":json.dumps(issuer).encode()}
        for folder in ("relay","enroll"):
            for name in ("server.pem","server.key","client-ca.pem","policy.json"):
                files[folder+"/"+name]=(root/name).read_bytes()
        for name in ("server-ca.pem","issuer.pem","issuer.key"):
            files["enroll/"+name]=(root/name).read_bytes()
        buf=io.BytesIO()
        with tarfile.open(fileobj=buf,mode="w") as archive:
            for name,body in files.items():
                entry=tarfile.TarInfo(name)
                entry.size=len(body)
                entry.uid=entry.gid=65532
                entry.mode=0o600
                archive.addfile(entry,io.BytesIO(body))
        mounts=[arg for k,v in volumes.items() for arg in ("-v",v+":/seed/"+k)]
        docker("run","--rm","-i","--network","none","--user","0:0","--read-only",*mounts,
               "--entrypoint","/bin/sh",self.image,"-ec",
               "cd /seed; tar -xf -; chmod 700 relay enroll registry; chown 65532:65532 relay enroll registry",
               data=buf.getvalue())
        registry=volumes["registry"]+":"+REG
        issuer_args=["-v",volumes["enroll"]+":"+PKI+":ro","-v",registry,
                     "--no-healthcheck","--entrypoint","/usr/local/bin/afds-enroll"]
        docker("run","--rm","--network","none",*COMMON,*issuer_args,self.image,"init")
        self.ports = {}
        for name,internal,local,options in (
            (self.issuer,49158,ca,[*issuer_args,self.image,"serve"]),
            (self.nas,49157,nas,["--tmpfs","/tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777",
                "-v",volumes["relay"]+":/etc/afds:ro","-v",registry+":ro","-e","AFDS_REGISTRY="+REG+"/registry.json",
                self.image])):
            # Docker dynamically reassigns anonymous host ports on restart.
            published=int(sp.check_output(["python.exe","-I","-c",
                "import socket; s=socket.socket(); s.bind(('127.0.0.1',0)); print(s.getsockname()[1])"]))
            ident=docker("run","-d","--name",name,"--label","afds.test="+self.prefix,*COMMON,
                         "-p",f"127.0.0.1:{published}:{internal}",*options).decode()
            self.stack.callback(docker,"rm","-f","-v",ident)
            detail=json.loads(docker("inspect",ident))[0]
            assert detail["Config"]["User"]=="65532:65532" and detail["HostConfig"]["ReadonlyRootfs"]
            assert "ALL" in detail["HostConfig"]["CapDrop"]
            rw={m["Destination"]:m["RW"] for m in detail["Mounts"]}
            assert rw[REG]==(name==self.issuer)
            assert (PKI in rw)==(name==self.issuer)
            binding,=detail["NetworkSettings"]["Ports"][str(internal)+"/tcp"]
            assert binding["HostIp"]=="127.0.0.1"
            assert int(binding["HostPort"])==published
            self.ports[name,internal]=published
            forward(self.stack,local,published)
            print(name, "127.0.0.1:"+binding["HostPort"],flush=True)
        self.healthy()

    def healthy(self):
        for _ in range(25):
            if docker("inspect","--format","{{.State.Health.Status}}",self.nas)==b"healthy":
                assert docker("inspect","--format","{{.State.Running}}",self.issuer)==b"true"
                print("relay healthy, issuer running PASS",flush=True)
                return
            time.sleep(1)
        raise AssertionError("health timeout")

    def admin(self,args,success):
        if args==("init",):
            return ""
        proc=sp.run([*CLI,"exec",self.issuer,"afds-enroll",*args],capture_output=True,timeout=15)
        assert (proc.returncode==0)==success,args[:2]
        return proc.stdout.decode().strip()

    def read(self):
        return json.loads(docker("exec",self.issuer,"cat",REG+"/registry.json"))

    def write(self,ledger):
        # Simulated time window; only in this run's isolated issuer volume.
        docker("exec","-i",self.issuer,"sh","-ec",
               "cd /var/lib/afds-registry; umask 077; cat > simulated; mv simulated registry.json",
               data=json.dumps(ledger).encode())

    def restart(self):
        before=self.read()
        docker("restart",self.issuer,self.nas)
        self.healthy()
        for (name,internal),published in self.ports.items():
            assert docker("port",name,str(internal))==f"127.0.0.1:{published}".encode()
        assert self.read()==before
        print("restart preserved registration PASS",flush=True)


if __name__=="__main__":
    if not __debug__ or os.getuid()!=0 or not sys.flags.isolated:
        raise SystemExit("Run in isolated WSL test environment using python3 -I")
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
        lab=Deployment(stack)
        run(Path(tmp),Path(sys.argv[1]).resolve(),stack,lab)
        lab.healthy()
    assert not docker("ps","-aq","--filter","label=afds.test="+lab.prefix)
    assert not docker("volume","ls","-q","--filter","label=afds.test="+lab.prefix)
    print("Docker enrollment and cleanup PASS")
