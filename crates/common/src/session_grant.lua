-- Single-primary Redis. The same request may be retried after a connection reset.
local slot = redis.call('GET', KEYS[1])
if slot == ARGV[1] then return 1 end
local access, expires, refresh = string.match(slot or '', '^([^|]+)|(%d+)|(.*)$')
if ARGV[3] ~= '' then
    if refresh ~= ARGV[3] or redis.call('GET', 'eim:refresh:' .. refresh) ~= ARGV[2] then
        return 0
    end
end
local ttl = tonumber(ARGV[5])
local lifetime = tonumber(ARGV[6])
redis.call('SADD', KEYS[3], ARGV[4])
redis.call('EXPIRE', KEYS[3], ttl * 2)
redis.call('SET', KEYS[2], ARGV[2], 'EX', lifetime)
if access and ARGV[3] == '' then
    redis.call('SET', 'eim:revoked:' .. access, '1', 'EX', math.max(1, tonumber(expires) - tonumber(ARGV[7])))
    redis.call('SREM', KEYS[3], access)
end
if refresh and refresh ~= '' then redis.call('DEL', 'eim:refresh:' .. refresh) end
redis.call('SET', KEYS[1], ARGV[1], 'EX', math.max(ttl, lifetime))
return 1
