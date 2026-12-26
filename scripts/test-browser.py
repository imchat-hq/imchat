"""Run from clients/web or clients/admin after building. All business HTTP is mocked."""
from pathlib import Path
from subprocess import Popen
from time import sleep
from urllib.parse import urlparse
from urllib.request import build_opener, ProxyHandler

from playwright.sync_api import sync_playwright


def login(browser):
    # 固定中文界面环境：i18n 会按 navigator.language 自动切换，而脚本断言的是中文文案
    page = browser.new_page(locale="zh-CN")
    sent = []

    def route(req):
        path = urlparse(req.request.url).path
        if path == "/login":
            return req.fulfill(path="dist/index.html")
        if path.startswith("/assets/"):
            return req.fulfill(path="dist" + path)
        if path.endswith("/auth/login"):
            sent.append(req.request.post_data_json)
            return req.fulfill(status=401, json={"code": 1004, "message": "invalid"})
        req.fulfill(status=404, json={})

    page.route("**/*", route)
    page.goto("http://localhost/login")
    page.get_by_placeholder("用户名").fill("mock")
    page.get_by_placeholder("密码").fill("mock")
    otp = page.locator('input[autocomplete="one-time-code"]')
    assert otp.count() == 0
    submit = page.locator('button[type="submit"]')
    submit.click()
    otp.wait_for()
    assert not sent[0].get("totp_code")
    assert page.locator(".login-error, .ant-alert-error").count() == 0
    otp.fill("12345")
    assert submit.is_disabled()
    otp.fill("123456")
    submit.click()
    page.get_by_text("动态口令无效", exact=False).wait_for()
    assert sent[1]["totp_code"] == "123456"
    assert otp.input_value() == ""
    otp.fill("1")
    assert page.locator(".login-error, .ant-alert-error").count() == 0
    page.close()
    print("PASS login challenge and invalid code")


def messaging(browser):
    url = "http://127.0.0.1:15673"
    vite = Popen(["node_modules/.bin/vite", "--host", "127.0.0.1", "--port", "15673", "--strictPort"])
    try:
        opener = build_opener(ProxyHandler({}))
        for _ in range(100):
            assert vite.poll() is None
            try:
                opener.open(url, timeout=1).close()
                break
            except OSError:
                sleep(0.1)
        page = browser.new_page(locale="zh-CN")
        page.route("**/blank", lambda r: r.fulfill(content_type="text/html", body="<body/>"))
        page.route(url + "/api/**", lambda r: r.fulfill(status=503, json={}))
        page.goto(url + "/blank")
        page.evaluate("""async () => {
          window.client = await import('/src/api/client.ts');
          window.channel = await import('/src/api/imSocket.ts');
          window.box = await import('/src/api/outbox.ts');
          client.beginLogin('test-a');
          let down = true;
          window.fetch = async (path, options) => {
            if (path === '/api/v1/auth/refresh') {
              if (!options.credentials || options.credentials !== 'same-origin') throw Error('refresh must send cookie');
              if (down) return Response.json({}, { status: 503 });
              return Response.json({ token: 'rotated-a' });
            }
            return options.headers.authorization === 'Bearer rotated-a'
              ? Response.json({ok:true}) : Response.json({code:1005}, {status:401});
          };
          const failure = await client.api('/api/v1/me').catch(e => e.status);
          if (failure !== 503 || client.getToken() !== 'test-a') throw Error('lost session on outage');
          down = false;
          if (!(await client.api('/api/v1/me')).ok) throw Error('session not recovered');
          const tickets = [];
          window.fetch = () => new Promise(resolve => tickets.push(resolve));
          const sockets = [];
          window.WebSocket = class {
            static OPEN = 1;
            constructor(url) { sockets.push(this); this.url = url; this.readyState = 1; }
            close() {}
            send() {}
          };
          channel.setImSelfId('a');
          channel.startImSocket();
          channel.startImSocket();
          if (tickets.length !== 1) throw Error('duplicate ticket');
          channel.stopImSocket();
          client.beginLogin('test-b');
          channel.setImSelfId('b');
          channel.startImSocket();
          tickets[1](Response.json({ticket:'new'}));
          tickets[0](Response.json({ticket:'old'}));
          await new Promise(resolve => setTimeout(resolve, 50));
          if (sockets.length !== 1 || !sockets[0].url.endsWith('ticket=new')) throw Error('stale session');
          box.startQueue('b');
          const ok = await box.enqueue({msg_id:'tmp-x', client_msg_id:'x', sender_id:'b',
            conv_id:'conv', seq:0, ts:Date.now(), payload:{text:'test'},pending:true});
          if (!ok) throw Error('queue persistence failed');
          box.stopQueue();
          channel.stopImSocket();
        }""")
        page.reload()
        page.evaluate("""async () => {
          window.box = await import('/src/api/outbox.ts');
          box.startQueue('a');
          if (box.pendingFor('a','conv').length) throw Error('wrong account');
          box.stopQueue();
          box.startQueue('b');
        }""")
        page.wait_for_function("box.pendingFor('b','conv').length === 1")
        page.evaluate("""() => {
          window.requests = [];
          window.fetch = async (url, opts) => {
            requests.push(JSON.parse(opts.body));
            return Response.json({msg_id:'saved',conv_id:'conv',sender_id:'b',client_msg_id:'x',seq:1});
          };
        }""")
        page.wait_for_function("requests.length && box.pendingFor('b','conv').length === 0")
        assert page.evaluate("requests[0].client_msg_id") == "x"
        page.evaluate("""() => {
          window.reads = [];
          window.fetch = async (url, opts) => {
            reads.push(JSON.parse(opts.body).seq);
            return new Response(null, {status: reads.length === 1 ? 503 : 204});
          };
          box.reportRead('conv', 5);
          box.reportRead('conv', 4);
        }""")
        page.wait_for_function("reads.length === 1")
        page.evaluate("box.reportRead('conv', 9)")
        page.wait_for_function("reads.length === 2")
        assert page.evaluate("reads") == [5, 9]
        page.close()
        print("PASS refresh recovery, socket isolation, encrypted outbox and read retry")
    finally:
        vite.terminate()
        vite.wait(timeout=10)


with sync_playwright() as runtime:
    chromium = runtime.chromium.launch()
    login(chromium)
    if Path.cwd().name == "web":
        messaging(chromium)
    chromium.close()
