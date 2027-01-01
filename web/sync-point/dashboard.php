<?php
if (!defined('BASE')) exit;
session_name('SpindlePoint');
session_set_cookie_params(['lifetime'=>0,'path'=>substr(parse_url(BASE,PHP_URL_PATH),0,-strlen('index.php')),'secure'=>!LOCAL_TEST,'httponly'=>true,'samesite'=>'Strict']);
ini_set('session.use_strict_mode','1');
session_start();
$_SESSION['csrf']??=bin2hex(random_bytes(24));
function esc($text): string {return htmlspecialchars((string)$text,ENT_QUOTES,'UTF-8');}
function ago($ts): string {
    if (!$ts) return 'Waiting for first check-in';
    $age=max(0,time()-$ts);
    if ($age<60) return 'Just now';
    if ($age<3600) return intdiv($age,60).' min ago';
    if ($age<86400) return intdiv($age,3600).' h ago';
    return gmdate('M j, H:i',$ts).' UTC';
}
function token(): void {echo '<input type="hidden" name="csrf" value="'.esc($_SESSION['csrf']).'">';}
$auth=($_SESSION['until']??0)>$now && hash_equals(ADMIN,$_SESSION['owner']??'');
if ($_SERVER['REQUEST_METHOD']==='POST') {
    check(hash_equals($_SESSION['csrf'],$_POST['csrf']??''),403);
    if (isset($_POST['logout'])) {session_destroy(); header('Location: '.BASE, true,303); exit;}
    if (!$auth && isset($_POST['password'])) {
        if (hash_equals(ADMIN,hash('sha256',$_POST['password']))) {
            session_regenerate_id(true);
            $_SESSION=['until'=>$now+1200,'owner'=>ADMIN];
            header('Location: '.BASE,true,303);exit;
        }
        $bad=true;
    }
    if ($auth && isset($_POST['policy'])) {
        $group=$_POST['group']??'';
        check(is_string($group) && preg_match('/^[a-f0-9]{32}$/D',$group)===1);
        check(in_array($_POST['policy'],['relay','history'],true));
        $restrict=$_POST['policy']==='relay';
        check($restrict || ($_POST['allow']??'')==='yes',400,'Confirm that enrolled devices may share history.');
        sql('UPDATE pools SET relay_only=? WHERE pool=?',$restrict?1:0,$group);
        header('Location: '.BASE,true,303);exit;
    }
    if ($auth && isset($_POST['add'])) {
        $code=bin2hex(random_bytes(20));
        sql('DELETE FROM codes WHERE expires>0');
        sql('INSERT INTO codes VALUES(?,?)',hash('sha256',$code),$now+600);
        $_SESSION['code']=$code;
        header('Location: '.BASE,true,303);exit;
    }
}
if ($auth) {sweep($now); $_SESSION['until']=$now+1200;}
?><!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Spindle · Sync point</title><link rel="stylesheet" href="app.css"></head>
<body><main>
<header><strong><i>✳</i> Spindle <span>/ Sync point</span></strong>
<?php if ($auth): ?><form method="post"><?php token();?><a href="index.php">Refresh</a><button name="logout">Sign out</button></form><?php endif;?></header>
<?php if (!$auth): ?>
<section class="login"><small>OWNER ACCESS</small><h1>Sync dashboard</h1>
<p>Sign in to review delivery queues, device check-ins and traffic.</p>
<form method="post"><?php token();?><label>Dashboard password<input type="password" name="password" autocomplete="current-password" required></label>
<?php if (isset($bad)):?><p role="alert">Check your dashboard password.</p><?php endif;?>
<button class="primary">Sign in →</button></form></section>
<?php else: ?>
<h1>Delivery overview</h1>
<p>Snapshot at <?=gmdate('H:i:s',$now)?> UTC · Refresh manually to check for changes.</p>
<?php $pools=sql('SELECT * FROM pools ORDER BY created DESC')->fetchAll();
if (!$pools):?><section><h2>No groups connected</h2><p>On the first device, add the address below with your one-time setup code. Only that device can register other members.</p></section><?php endif;?>
<?php foreach($pools as $p):
$pool=$p['pool'];
$count=sql("SELECT count(*) AS n,coalesce(sum(bytes),0) AS total,coalesce(sum(target<>''),0) AS jobs,min(expires) AS expiry FROM queue WHERE pool=? AND expires>?", $pool,$now)->fetch();
$senders=sql("SELECT history_sender,count(*),max(expires) FROM queue WHERE pool=? AND history_sender<>'' AND expires>? GROUP BY history_sender",$pool,$now)->fetchAll(PDO::FETCH_NUM);
$history=array_sum(array_column($senders,1));
$devices=$count['n']-$count['jobs']-$history;
$members=sql("SELECT device,active,seen FROM devices WHERE pool=? ORDER BY seen DESC",$pool)->fetchAll();
$hours=array_fill_keys(range($now-$now%3600-23*3600,$now-$now%3600,3600),0);
$sent=0;$pulled=0;
foreach(sql('SELECT * FROM metrics WHERE pool=? AND hour>=?',$pool,array_key_first($hours)) as $m){
    $hours[$m['hour']]=$m['hits']; $sent+=$m['pushed']; $pulled+=$m['pulled'];
}
?>
<section><small>GROUP <?=esc(substr($pool,0,12))?></small>
<h2><?=$p['relay_only']?'Relay only':'History and relay'?></h2>
<form method="post"><?php token();?><input type="hidden" name="group" value="<?=esc($pool)?>">
<?php if ($p['relay_only']):?>
<p>History uploads and downloads are blocked across this group. Earlier encrypted copies expire on schedule.</p>
<details><summary>Change history access</summary>
<p><label><input style="width:auto" type="checkbox" required name="allow" value="yes"> Allow paired devices to exchange history, including unexpired copies</label></p>
<button name="policy" value="history">Allow history and relay</button></details>
<?php else:?>
<button name="policy" value="relay">Restrict group to relay only</button>
<?php endif;?></form>
<div class="cards">
<div>History updates<b><?=$history?></b></div>
<div>Device updates<b><?=$devices?></b></div>
<div>Addressed deliveries<b><?=$count['jobs']?></b></div>
<div>Queue space<b><?=round($count['total']/1048576,2)?> <span>/ 32 MiB</span></b></div>
</div>
<?php foreach($senders as [$id,$n,$until]):?>
<p>History from <code><?=esc(substr($id,0,12))?></code> · <?=$n?> updates · last expires <?=gmdate('Y-m-d H:i:s',$until)?> UTC</p>
<?php endforeach;?>
<h2>Last 24 hours</h2>
<div class="bars" aria-label="Hourly requests"><?php foreach($hours as $h=>$v):?><meter min="0" max="<?=max(1,max($hours))?>" value="<?=$v?>" title="<?=gmdate('H:i',$h)?> UTC · <?=$v?> requests"></meter><?php endforeach;?></div>
<p><?=array_sum($hours)?> requests · <?=$sent?> accepted · <?=$pulled?> fetched</p>
<h2>Devices</h2>
<?php foreach ($members as $d):?><div class="row"><code title="<?=esc($d['device'])?>"><?=esc(substr($d['device'],0,12))?></code>
<span><?=$d['active']?($d['device']===$p['owner']?'Owner':'Member'):'Revoked'?></span><span><?=ago($d['seen'])?></span></div><?php endforeach;?>
</section><?php endforeach;?>
<section><h2>Connect a group</h2><code><?=esc(BASE)?></code>
<p>Add this URL under Settings → Sync → Network and servers. Use a code only on the group owner. Paired devices use the same URL without a code.</p>
<form method="post"><?php token();?><button name="add">New one-time code</button></form>
<?php if(isset($_SESSION['code'])):?><p>Valid for ten minutes. Creating another code replaces this one.</p><code><?=esc($_SESSION['code'])?></code><?php unset($_SESSION['code']);endif;?></section>
<footer>Device updates include signed membership and wrapped keys. History and device updates expire in 7 days. Addressed deliveries expire in 15 minutes. Counts include fetched entries until expiry. This dashboard cannot read conversations or execute jobs.</footer>
<?php endif;?></main></body></html>
