<?php
// Spindle's Box token exchange. Configure the three BOX_* values on the HTTPS
// server. Box requires a confidential client secret even for desktop clients.
declare(strict_types=1);
header('Cache-Control: no-store');
header('Referrer-Policy: no-referrer');
header('X-Content-Type-Options: nosniff');
const LOOPBACK = 'http://127.0.0.1:51488/spindle/connect';

function reject(int $status = 400): never {
    http_response_code($status);
    header('Content-Type: application/json');
    exit('{"error":"invalid_request"}');
}
function b64(string $s): string {
    return rtrim(strtr(base64_encode($s), '+/', '-_'), '=');
}
function pack_ticket(array $data, string $type, string $key): string {
    $nonce = random_bytes(12);
    $tag = '';
    $body = openssl_encrypt(json_encode($data, JSON_THROW_ON_ERROR), 'aes-256-gcm',
        $key, OPENSSL_RAW_DATA, $nonce, $tag, $type);
    if ($body === false) reject(503);
    return b64($nonce . $tag . $body);
}
function unpack_ticket(string $ticket, string $type, string $key): array {
    if (strlen($ticket) > 8192) reject();
    $bytes = base64_decode(strtr($ticket, '-_', '+/'), true);
    if ($bytes === false || strlen($bytes) < 29) reject();
    $body = openssl_decrypt(substr($bytes, 28), 'aes-256-gcm', $key, OPENSSL_RAW_DATA,
        substr($bytes, 0, 12), substr($bytes, 12, 16), $type);
    $data = $body === false ? null : json_decode($body, true);
    if (!is_array($data) || ($data['until'] ?? 0) < time()) reject();
    return $data;
}
function redirect_to(string $origin, array $query): never {
    header('Location: ' . $origin . '?' . http_build_query($query, '', '&', PHP_QUERY_RFC3986), true, 303);
    exit;
}
function field(array $input, string $name): string {
    $value = $input[$name] ?? '';
    if (!is_string($value) || strlen($value)>8192) reject();
    return $value;
}

$id = getenv('BOX_CLIENT_ID');
$secret = getenv('BOX_CLIENT_SECRET');
$callback = getenv('BOX_CALLBACK_URL');
if (!$id || !$secret || !$callback || parse_url($callback, PHP_URL_SCHEME) !== 'https') reject(503);
$key = hash_hkdf('sha256', $secret, 32, 'Spindle Box OAuth tickets v1');
if ($_SERVER['REQUEST_METHOD'] === 'GET') {
    if (isset($_GET['code']) || isset($_GET['error'])) {
        $state = unpack_ticket(field($_GET,'state'), 'authorize', $key);
        if (isset($_GET['error'])) redirect_to(LOOPBACK, ['state'=>$state['client_state'],'error'=>'access_denied']);
        $code = field($_GET, 'code');
        if ($code === '') reject();
        $grant = pack_ticket(['until'=>time()+120,'challenge'=>$state['challenge'],'code'=>$code], 'exchange', $key);
        redirect_to(LOOPBACK, ['state'=>$state['client_state'],'code'=>$grant]);
    }
    $challenge = field($_GET, 'code_challenge');
    $clientState = field($_GET, 'state');
    $scope = field($_GET, 'scope');
    if (field($_GET,'client_id') !== $id || field($_GET,'redirect_uri') !== LOOPBACK
        || field($_GET,'code_challenge_method') !== 'S256' || field($_GET,'response_type') !== 'code'
        || !preg_match('/^[A-Za-z0-9_-]{43}$/D', $challenge)
        || !preg_match('/^[A-Za-z0-9_-]{32,128}$/D', $clientState)
        || !in_array($scope,['root_readonly','root_readwrite'],true)) reject();
    $ticket = pack_ticket(['until'=>time()+300,'challenge'=>$challenge,'client_state'=>$clientState], 'authorize', $key);
    redirect_to('https://account.box.com/api/oauth2/authorize', [
        'client_id'=>$id,'redirect_uri'=>$callback,'response_type'=>'code','scope'=>$scope,'state'=>$ticket
    ]);
}
if ($_SERVER['REQUEST_METHOD'] !== 'POST' || field($_POST,'client_id') !== $id) reject();
$grant = field($_POST, 'grant_type');
$form = ['grant_type'=>$grant, 'client_id'=>$id, 'client_secret'=>$secret];
if ($grant === 'authorization_code') {
    $ticket = unpack_ticket(field($_POST,'code'), 'exchange', $key);
    $verifier = field($_POST,'code_verifier');
    if (field($_POST,'redirect_uri') !== LOOPBACK || !preg_match('/^[A-Za-z0-9._~-]{43,128}$/D',$verifier)
        || !hash_equals($ticket['challenge'],b64(hash('sha256',$verifier,true)))) reject();
    $form['code'] = $ticket['code'];
    $form['redirect_uri'] = $callback;
} elseif ($grant === 'refresh_token' && field($_POST,'refresh_token') !== '') {
    $form['refresh_token'] = field($_POST,'refresh_token');
} else reject();
$ch = curl_init('https://api.box.com/oauth2/token');
curl_setopt_array($ch,[CURLOPT_POST=>true,CURLOPT_POSTFIELDS=>http_build_query($form),
    CURLOPT_RETURNTRANSFER=>true,CURLOPT_TIMEOUT=>15,CURLOPT_FOLLOWLOCATION=>false]);
$raw = curl_exec($ch);
$status = curl_getinfo($ch,CURLINFO_RESPONSE_CODE);
if ($raw === false || $status !== 200) reject($status===400 ? 400 : 502);
$token = json_decode($raw,true);
if (!is_array($token) || empty($token['access_token'])) reject(502);
header('Content-Type: application/json');
echo json_encode(array_intersect_key($token,array_flip(['access_token','refresh_token','expires_in','token_type'])));
