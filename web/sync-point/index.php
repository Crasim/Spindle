<?php
declare(strict_types=1);
// A short-lived transactional queue. No filesystem, model or command execution API.
ini_set('display_errors', '0');
header('Cache-Control: no-store');
header("Content-Security-Policy: default-src 'none'; style-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'");
header('X-Content-Type-Options: nosniff');
header('Referrer-Policy: no-referrer');
require __DIR__.'/settings.php';
const CAP = 33554432;
const TTL = 604800;
const PAGE = 1048576;
function reply(array $data, int $status=200): never {
    http_response_code($status);
    header('Content-Type: application/json');
    echo json_encode($data, JSON_THROW_ON_ERROR);
    exit;
}
function check(bool $ok, int $status=400, string $msg='Invalid request'): void {
    global $db;
    if (!$ok) {
        if (isset($db) && $db->inTransaction()) $db->rollBack();
        reply(['error'=>$msg], $status);
    }
}
function sql(string $s, ...$args): PDOStatement {
    global $db;
    $st=$db->prepare($s);
    $st->execute($args);
    return $st;
}
function scalar(string $s,...$args): mixed {return sql($s,...$args)->fetchColumn();}
function id64($s): bool {return is_string($s) && preg_match('/^[a-f0-9]{64}$/D',$s)===1;}
function verify(string $key,string $sig,string $msg): bool {
    $s=base64_decode($sig,true);
    return id64($key) && $s!==false && strlen($s)===64 && sodium_crypto_sign_verify_detached($s,$msg,hex2bin($key));
}
function member(string $pool,string $key): bool {
    return (bool)scalar('SELECT 1 FROM devices WHERE pool=? AND device=? AND active=1',$pool,$key);
}
function setup(): PDO {
    umask(0077);
    $root=realpath($_SERVER['DOCUMENT_ROOT']);
    check($root!==false && is_dir($root) && dirname($root)!==$root,503);
    $dir=dirname($root).'/.spindle-sync-'.substr(hash('sha256',BASE),0,12);
    if (!is_dir($dir)) @mkdir($dir,0700);
    check(realpath($dir)===realpath(dirname($root)).DIRECTORY_SEPARATOR.basename($dir) && !is_link($dir),503);
    $db=new PDO('sqlite:'.$dir.'/queue.sqlite', null,null,[PDO::ATTR_ERRMODE=>PDO::ERRMODE_EXCEPTION,PDO::ATTR_TIMEOUT=>3]);
    $db->exec("PRAGMA foreign_keys=ON");
    if ((int)$db->query('PRAGMA user_version')->fetchColumn()<3) {
        $db->exec("CREATE TABLE IF NOT EXISTS pools(pool TEXT PRIMARY KEY, owner TEXT, created INTEGER, revision INTEGER DEFAULT 0, preferences TEXT);
        CREATE TABLE IF NOT EXISTS codes(digest TEXT PRIMARY KEY, expires INTEGER);
        CREATE TABLE IF NOT EXISTS devices(pool TEXT, device TEXT, active INTEGER, seen INTEGER, proof TEXT, PRIMARY KEY(pool,device));
        CREATE TABLE IF NOT EXISTS requests(at INTEGER, pool TEXT, device TEXT, nonce TEXT PRIMARY KEY);
        CREATE INDEX IF NOT EXISTS by_time ON requests(at);
        CREATE INDEX IF NOT EXISTS by_device ON requests(pool,device,at);
        CREATE TABLE IF NOT EXISTS queue(seq INTEGER PRIMARY KEY AUTOINCREMENT, pool TEXT, id TEXT, target TEXT, expires INTEGER, bytes INTEGER, payload TEXT, UNIQUE(pool,id));
        CREATE INDEX IF NOT EXISTS by_pool ON queue(pool,seq);
        CREATE INDEX IF NOT EXISTS garbage ON queue(expires);
        CREATE TABLE IF NOT EXISTS frames(pool TEXT, sender TEXT, target TEXT, expires INTEGER, payload TEXT, PRIMARY KEY(pool,sender,target));
        CREATE TABLE IF NOT EXISTS rooms(room TEXT PRIMARY KEY, pool TEXT, expires INTEGER, messages INTEGER DEFAULT 0);
        CREATE TABLE IF NOT EXISTS handshake(seq INTEGER PRIMARY KEY,room TEXT REFERENCES rooms(room) ON DELETE CASCADE,side INTEGER,payload TEXT);
        CREATE TABLE IF NOT EXISTS metrics(pool TEXT, hour INTEGER, hits INTEGER, pushed INTEGER, pulled INTEGER, PRIMARY KEY(pool,hour));
        CREATE TABLE IF NOT EXISTS housekeeping(id INTEGER PRIMARY KEY, next INTEGER);
        INSERT OR IGNORE INTO housekeeping VALUES(1,0);
        PRAGMA user_version=3;");
        if ((int)$db->query('SELECT count(*) FROM pools')->fetchColumn()===0) {
            $db->exec("INSERT OR IGNORE INTO codes VALUES('".SETUP."',0)");
        }
    }
    // Classify existing signed envelopes once, without opening their contents.
    // An unknown header must never be returned to a relay-only group.
    if ((int)$db->query('PRAGMA user_version')->fetchColumn()<4) {
        $db->beginTransaction();
        $db->exec('UPDATE housekeeping SET next=next WHERE id=1');
        if ((int)$db->query('PRAGMA user_version')->fetchColumn()<4) {
            $db->exec("ALTER TABLE pools ADD COLUMN relay_only INTEGER NOT NULL DEFAULT 0;
                ALTER TABLE queue ADD COLUMN history_sender TEXT NOT NULL DEFAULT ''");
            $read=$db->prepare("SELECT seq,payload FROM queue WHERE target='' AND seq>? ORDER BY seq LIMIT 1");
            $mark=$db->prepare('UPDATE queue SET history_sender=? WHERE seq=?');
            $after=0;
            while (true) {
                $read->execute([$after]);
                $r=$read->fetch();
                $read->closeCursor();
                if (!$r) break;
                $after=$r['seq'];
                $head=json_decode(base64_decode($r['payload'],true),true,12,JSON_THROW_ON_ERROR);
                if (!in_array($head['kind']??'',['devices','keys'],true)) {
                    $mark->execute([id64($head['device']??'')?$head['device']:'unknown',$after]);
                }
            }
            $db->exec('PRAGMA user_version=4');
        }
        $db->commit();
    }
    return $db;
}
function sweep(int $now): void {
    if (scalar('SELECT next FROM housekeeping WHERE id=1')>$now) return;
    sql('UPDATE housekeeping SET next=? WHERE id=1',$now+60);
    sql('DELETE FROM requests WHERE at<?',$now-650);
    sql('DELETE FROM queue WHERE seq IN (SELECT seq FROM queue WHERE expires<=? LIMIT 512)',$now);
    sql('DELETE FROM metrics WHERE hour<?',$now-7*86400);
    sql('DELETE FROM frames WHERE expires<=?',$now);
    sql('DELETE FROM rooms WHERE expires<=?',$now);
    sql('DELETE FROM codes WHERE expires>0 AND expires<=?',$now);
}
// Only an enrolled owner can open a room. The random QR room name is
// independent of the SPAKE2 password. No group key or pairing secret is posted.
function handshake(int $now): never {
    global $db;
    check($_SERVER['REQUEST_METHOD']==='POST' && ($_SERVER['CONTENT_LENGTH']??0)<=1100000,413);
    $b=json_decode(file_get_contents('php://input',false,null,0,1100001),true,8,JSON_THROW_ON_ERROR);
    $room=$b['room']??''; $side=$b['side']??null;
    check(id64($room) && in_array($side,[0,1],true));
    check((int)scalar('SELECT expires FROM rooms WHERE room=?',$room)>$now,404,'No active pairing');
    $db->beginTransaction();
    if (isset($b['send'])) {
        $payload=$b['send'];
        check(is_string($payload) && strlen($payload)<=1048576);
        check(sql('UPDATE rooms SET messages=messages+1 WHERE room=? AND messages<64 AND expires>?',$room,$now)->rowCount()===1,429);
        check(scalar('SELECT count(*) FROM handshake WHERE room=?',$room)<4,429);
        sql('INSERT INTO handshake(room,side,payload) VALUES(?,?,?)',$room,$side,$payload);
    }
    $r=sql('SELECT seq,payload FROM handshake WHERE room=? AND side=? ORDER BY seq LIMIT 1',$room,1-$side)->fetch();
    if ($r && !isset($b['peek']) && !isset($b['send'])) sql('DELETE FROM handshake WHERE seq=?',$r['seq']);
    $db->commit();
    reply(['waiting'=>(bool)$r,'value'=>isset($b['peek']) || isset($b['send'])?null:($r['payload']??null)]);
}
function api(string $op,string $path,string $device,string $signature,string $stamp,string $nonce,string $raw,int $now): array {
    global $db;
    check(preg_match('/^\d{13}$/D',$stamp)===1 && abs($now-(int)($stamp/1000))<=300,401,'Check the device clock');
    check(preg_match('/^[a-f0-9]{32}$/D',$nonce)===1 && strlen($path)<=240 && in_array($op,['GET','PUT','POST','DELETE'],true));
    $proof="spindle-sync|$op|".BASE.$path."|$stamp|$nonce|".hash('sha256',$raw);
    check(verify($device,$signature,$proof),401,'Invalid signature');
    $b=$raw==='' ? [] : json_decode($raw,true,16,JSON_THROW_ON_ERROR);
    check(is_array($b));
    $creating=($path==='/v1/spaces' && $op==='POST');
    if ($creating) {
        $pool=$b['space']??'';
        check(is_string($pool) && preg_match('/^[a-f0-9]{32}$/D',$pool)===1 && ($b['device']??null)===$device);
        $route='create';
        $code=hash('sha256',$b['setup']??'');
        check((bool)scalar('SELECT 1 FROM codes WHERE digest=? AND (expires=0 OR expires>?)',$code,$now),403,'Setup code is invalid or already used');
    } else {
        check(preg_match('~^/v1/spaces/([0-9a-f]{32})/(.+)$~D',$path,$m)===1);
        [,$pool,$route]=$m;
        check(member($pool,$device),403,'Device not enrolled in this group');
    }
    $db->beginTransaction();
    check(sql('INSERT OR IGNORE INTO requests VALUES(?,?,?,?)',$now,$pool,$device,$nonce)->rowCount()===1,409,'Request already received');
    sweep($now);
    check(scalar('SELECT count(*) FROM requests WHERE pool=? AND device=? AND at>=?',$pool,$device,$now-60)<=90,429,'Slow down and try again later');
    if ($creating) {
        check(sql('DELETE FROM codes WHERE digest=? AND (expires=0 OR expires>?)',$code,$now)->rowCount()===1,403);
        check(!scalar('SELECT 1 FROM pools WHERE pool=?',$pool),409,'Group already exists');
        check(scalar('SELECT count(*) FROM pools')<16,409,'Group limit reached');
        sql('INSERT INTO pools(pool,owner,created,relay_only) VALUES(?,?,?,?)',$pool,$device,$now,($b['history']??false)===true?0:1);
        sql('INSERT INTO devices VALUES(?,?,1,?,?)',$pool,$device,$now,$signature);
    }
    check(member($pool,$device),403);
    $owner=scalar('SELECT owner FROM pools WHERE pool=?',$pool);
    $relay=(bool)scalar('SELECT relay_only FROM pools WHERE pool=?',$pool);
    $visible=($relay || ($b['relay_only']??false)===true)?" AND history_sender=''":"";
    sql('UPDATE devices SET seen=? WHERE pool=? AND device=?',$now,$pool,$device);
    $out=['ok'=>true]; $sent=0; $received=0;
    if ($creating) {
        $out['owner']=$device;
    } elseif ($route==='devices' && $op==='POST') {
        check($owner===$device,403,'Only the group owner can admit devices');
        $other=$b['device']??'';
        check(id64($other) && scalar('SELECT count(*) FROM devices WHERE pool=?',$pool)<128);
        check(!scalar('SELECT 1 FROM devices WHERE pool=? AND device=? AND active=0',$pool,$other),403,'Device revoked');
        sql('INSERT OR IGNORE INTO devices VALUES(?,?,1,0,?)',$pool,$other,json_encode([$proof,$signature,$raw]));
    } elseif ($op==='DELETE' && preg_match('~^devices/([a-f0-9]{64})$~D',$route,$m)) {
        check($owner===$device && $m[1]!==$owner,403);
        sql('UPDATE devices SET active=0,proof=? WHERE pool=? AND device=?',json_encode([$proof,$signature]),$pool,$m[1]);
        sql('DELETE FROM queue WHERE pool=? AND target=?',$pool,$m[1]);
        sql('DELETE FROM frames WHERE pool=? AND (target=? OR sender=?)',$pool,$m[1],$m[1]);
    } elseif ($route==='preferences' && $op==='PUT') {
        check($owner===$device,403);
        check(strlen($raw)<=1024 && is_int($b['revision']??null) && $b['revision']>0);
        check(sql('UPDATE pools SET revision=?,preferences=? WHERE pool=? AND revision<?',$b['revision'],json_encode([$proof,$signature,$raw]),$pool,$b['revision'])->rowCount()===1,409);
    } elseif ($op==='GET' && preg_match('~^records\?since=([0-9]{0,19})$~D',$route,$m)) {
        $cursor=(int)$m[1]; $ids=[];
        foreach (sql("SELECT id,seq FROM queue WHERE pool=? AND seq>? AND (target='' OR target=?) AND expires>?$visible ORDER BY seq LIMIT 401",$pool,$cursor,$device,$now) as $r) {
            if (count($ids)===400) break;
            $ids[]=$r['id']; $cursor=$r['seq'];
        }
        $out=['ids'=>$ids,'cursor'=>(string)$cursor,'byte_pages'=>true,'more'=>count($ids)===400,
            'relay_only'=>$relay,'owner'=>$owner,'preferences'=>scalar('SELECT preferences FROM pools WHERE pool=?',$pool)];
    } elseif ($route==='pair' && $op==='POST') {
        check($owner===$device && id64($b['room']??''),403);
        sql('DELETE FROM rooms WHERE pool=?',$pool);
        sql('INSERT INTO rooms(room,pool,expires) VALUES(?,?,?)',$b['room'],$pool,$now+600);
    } elseif ($route==='frames' && $op==='POST') {
        $to=$b['target']??'';
        check(id64($to) && $to!==$device && member($pool,$to),403);
        $payload=$b['frame']??'';
        check(is_string($payload) && strlen($payload)<=90000);
        $frame=json_decode(base64_decode($payload,true),true,12,JSON_THROW_ON_ERROR);
        check(($frame['space']??null)===$pool && ($frame['device']??null)===$device && ($frame['kind']??null)==='chat');
        $sig=$frame['sig']??''; $frame['sig']='';
        check(verify($device,$sig,json_encode($frame,JSON_THROW_ON_ERROR|JSON_UNESCAPED_SLASHES|JSON_UNESCAPED_UNICODE)),403);
        check(scalar('SELECT count(*) FROM frames WHERE pool=? AND expires>?',$pool,$now)<64,429);
        sql('INSERT OR REPLACE INTO frames VALUES(?,?,?,?,?)',$pool,$device,$to,$now+90,$payload);
        $sent=1;
    } elseif ($route==='get' && $op==='POST') {
        $ids=$b['ids']??null;
        check(is_array($ids) && count($ids)<=100);
        $records=[]; $size=0; $advanced=0;
        foreach ($ids as $id) {
            check(id64($id));
            $r=sql("SELECT bytes,payload FROM queue WHERE pool=? AND id=? AND (target='' OR target=?) AND expires>?$visible",$pool,$id,$device,$now)->fetch();
            if ($r) {
                if ($records && $size+$r['bytes']>PAGE) break;
                $records[]=$r['payload']; $size+=$r['bytes']; $received++;
            }
            $advanced++;
        }
        $out=compact('records','advanced');
    } elseif ($route==='records' && $op==='PUT') {
        check(is_array($b['records']??null) && count($b['records'])<=100);
        $used=(int)scalar('SELECT coalesce(sum(bytes),0) FROM queue WHERE pool=?',$pool);
        foreach ($b['records'] as $r) {
            $bytes=base64_decode($r['data']??'',true);
            check($bytes!==false && strlen($bytes)<=PAGE && hash('sha256',$bytes)===($r['id']??null));
            $e=json_decode($bytes,true,12,JSON_THROW_ON_ERROR);
            check(($e['v']??0)===1 && ($e['space']??null)===$pool && in_array($e['kind']??'',['devices','keys','chat','project','settings'],true));
            $sig=$e['sig']??''; $e['sig']='';
            check(member($pool,$e['device']??'') && verify($e['device'],$sig,json_encode($e,JSON_THROW_ON_ERROR|JSON_UNESCAPED_SLASHES|JSON_UNESCAPED_UNICODE)),403,'Unverified record');
            $target=$r['target']??'';
            check($target==='' || (id64($target) && member($pool,$target)),403);
            check(($target!=='')===($e['kind']==='settings'),400,'Jobs require a recipient');
            $expires=$now+($target==='' ? TTL : 900);
            $history=in_array($e['kind'],['chat','project'],true);
            check(!$relay || !$history,403,'This group permits relay only. Choose Relay only under Check-ins.');
            if (sql('INSERT OR IGNORE INTO queue(pool,id,target,expires,bytes,payload,history_sender) VALUES(?,?,?,?,?,?,?)',$pool,$r['id'],$target,$expires,strlen($bytes),$r['data'],$history?$e['device']:'')->rowCount()) {
                $used+=strlen($bytes); $sent++;
                check($used<=CAP,413,'Group queue full. Sync directly with a peer.');
            }
        }
    } else check(false,404,'Unsupported operation');
    if ($route==='frames' || isset($out['ids'])) {
        $out['frames']=sql('SELECT payload FROM frames WHERE pool=? AND target=? AND expires>? ORDER BY expires DESC LIMIT 6',$pool,$device,$now)->fetchAll(PDO::FETCH_COLUMN);
        $received+=count($out['frames']);
    }
    sql('INSERT INTO metrics VALUES(?,?,1,?,?) ON CONFLICT(pool,hour) DO UPDATE SET hits=hits+1,pushed=pushed+excluded.pushed,pulled=pulled+excluded.pulled',$pool,$now-$now%3600,$sent,$received);
    $db->commit();
    return $out;
}
try {
    $secure=($_SERVER['HTTPS']??'')==='on' || ($_SERVER['SERVER_PORT']??'')==='443';
    check((LOCAL_TEST && $_SERVER['REMOTE_ADDR']==='127.0.0.1') || $secure,403,'HTTPS required');
    check(strtolower($_SERVER['HTTP_HOST']??'')===parse_url(BASE,PHP_URL_HOST).(parse_url(BASE,PHP_URL_PORT)?':'.parse_url(BASE,PHP_URL_PORT):''),400,'Wrong host');
    check(extension_loaded('sodium') && extension_loaded('pdo_sqlite'),503,'Enable sodium and pdo_sqlite in cPanel');
    $now=time();
    $db=setup();
    if (isset($_SERVER['HTTP_X_SPINDLE_PAIR'])) handshake($now);
    if (isset($_SERVER['HTTP_X_SPINDLE_PATH'])) {
        check($_SERVER['REQUEST_METHOD']==='POST' && ($_SERVER['CONTENT_LENGTH']??0)<=1600000,413);
        $raw=file_get_contents('php://input',false,null,0,1600001);
        check(strlen($raw)<=1600000,413);
        reply(api($_SERVER['HTTP_X_SPINDLE_METHOD']??'',$_SERVER['HTTP_X_SPINDLE_PATH'],$_SERVER['HTTP_X_SPINDLE_DEVICE']??'',
            $_SERVER['HTTP_X_SPINDLE_SIG']??'',$_SERVER['HTTP_X_SPINDLE_TIME']??'',$_SERVER['HTTP_X_SPINDLE_NONCE']??'',$raw,$now));
    }
    if (isset($_GET['capabilities'])) reply(['version'=>1,'dashboard'=>true,'viewer'=>'off','max_page_bytes'=>PAGE,'min_refresh_seconds'=>30]);
    require __DIR__.'/dashboard.php';
} catch (Throwable $error) {
    if (isset($db) && $db->inTransaction()) $db->rollBack();
    reply(['error'=>$error instanceof PDOException ? 'Queue storage unavailable' : 'Invalid request'], $error instanceof PDOException ? 503 : 400);
}
